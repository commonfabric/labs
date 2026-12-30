# Server host

Module 11 of [the runtime](README.md). It specifies the server
process around the native build of the core: its threads, its transport, how
a session is bound to a principal, how events queue for a space's sequencer,
how parked spaces are found and woken, what a fault does, and where work is
counted. Review it with knowledge of the server and its deployment.

## Scope

The server host runs in its own Rust process (D15). The `serve` entry
point of `cf` starts the host in `runtime/core/server/` (D35).
It carries bytes and decides scheduling. It holds no
meaning: it parses no row, evaluates no function, and makes no label
decision. The compiler it runs is a function of bytes (PLAN-90), and the
host reads nothing of a compile's result beyond its envelope (SERVER-54).

What the core does behind its entry points is in
[Core execution](04-core-execution.md). What a commit writes is in
[Store and commit](06-store-and-commit.md). What the messages of the client
protocol carry is in [Client and rendering](09-client-and-rendering.md).
Messages between servers are in
[Across spaces and servers](12-across-spaces-and-servers.md). Connectors are
in [Effects and agents](10-effects-and-agents.md).

## Design

### The process

One process serves many spaces. Its threads are of five kinds:

| Threads | What they do | What they never do |
| --- | --- | --- |
| Network | Accept connections, read and write frames, authenticate sessions | Enter the core for a space's write |
| Space workers | Run a space's turn: take its queued events as one batch, run them, commit | Run two turns of one space at once |
| Readers | Serve `read` at a durable position from the memory image or from SQLite | Wait for a space worker |
| Timer | Fire the frame tick, due rules, lease renewals, and idle parking. Open a space whose calls are due, and evaluate them | Take an event from a session |
| Compile workers | Compile a bundle a session sent, or start and watch the child process that compiles it | Enter the core, or run inside a space's turn |

Each thread that may run pattern code has a stack of 8 MiB.

- **SERVER-1.** A space with queued work is one entry on a shared run queue.
  Any space worker may take it. A flag on the space keeps two workers from
  running it together, so a space's sequencer is one logical thread although
  no thread is dedicated to it.
- **SERVER-2.** One turn of a space is one batch. A batch has a cap on its
  events, on the bytes of their arguments, and on the sum of their fuel.
  An event whose arguments alone pass the cap on bytes is a batch of its
  own. After its turn a space goes to the
  back of the run queue if it has more work. One space's work therefore
  delays another's by at most one batch.
- **SERVER-3.** The sync of a batch does not hold a space worker. The worker
  hands the sync to a small pool and takes the next space. The space is not
  runnable again until its sync completes, and events that arrive meanwhile
  form its next batch.
- **SERVER-4.** Background work for a space, such as a migration's batches,
  an index build, or a checkpoint of the write-ahead log, is queued as turns
  of that space with a budget of about one millisecond each. It never runs
  inside another space's turn and never ahead of that space's queued events.
- **SERVER-5.** The host enters the core once per message, per batch, per
  read, and per frame tick. A plan and its functions are installed once and
  named by handle afterward. No call carries a function, and no call is made
  per row.
- **SERVER-6.** The host's sources contain no identifier of any pattern, and
  no relation name, column name, role name, or layout that a pattern
  defines. A convention the engine depends on is declared in a plan or in
  this specification. A mechanical check over the host's sources enforces
  this.
- **SERVER-7.** The number of space workers, readers, and sync threads is
  configuration. A target that depends on spaces running in parallel is
  measured with that many workers on the reference machine, and not derived
  from a run on one thread.

### Transport

- **SERVER-8.** A browser reaches the server over one WebSocket on TLS, and
  over one HTTP request for the first screen
  ([Client and rendering](09-client-and-rendering.md)). Frames are binary.
  Their payload is the encoding the `abi` crate defines, which the host
  passes to the core unparsed beyond the envelope it needs for routing: the
  kind of message, the space (by full `SpaceId`, by the 32-byte
  `space_digest` of [SPACE-1](21-spaces-and-membership.md#what-a-space-is) on
  an opening `micro` frame or `seal`, or by `(session_slot, burst_slot)` on a
  continuation `micro` frame resolved from the session's open-burst table,
  CLIENT-113), and a request identifier on messages that pair a request with
  a response or outcome (`micro` frames carry no request identifier).
- **SERVER-9.** Every message kind has one specified byte encoding. A test
  encodes and decodes each kind. A size the server reports for a message is
  the length of its encoding.
- **SERVER-10.** A request identifier is carried from the client's message
  to the outcome and to the deltas the event caused, so one gesture can be
  traced through the queue, the turn, the sync, and the send.
- **SERVER-11.** The server sends an outcome only after the batch that holds
  the event is durable, and sends a confirmed delta only for a durable
  position (while speculative live-root deltas are tagged `provisional` or
  `reverted` with no durable position change, VIEW-93). The session that
  sent the event gets the outcome without waiting for the changes that the
  batch causes in other sessions.
- **SERVER-12.** Each session has a bounded outbound buffer. When a session
  does not read, the server drops that session's queued deltas, marks its
  subscriptions for resynchronization, and continues. A slow session never
  delays a commit or another session.

### Sessions

A _session_ is one authenticated connection, bound to one principal for its
whole life.

- **SERVER-13.** A session is authenticated by a signature, in the existing
  identity formats, over a challenge the server chose for that connection
  and over the server's own identity. A challenge is used once.
- **SERVER-14.** The acting principal of every event, read, and subscription
  on a session is the session's principal
  ([LABEL-24](08-labels-and-policy.md#the-acting-principal-and-evidence)).
  No field of any message selects a principal. A message that names another
  principal in its body is run as the session's principal or refused.
- **SERVER-15.** A session that acts for another principal presents a
  chain of delegations, which the identity library verifies
  ([Identity and delegation](22-identity-and-delegation.md#a-delegation)).
  The server checks it when the session opens and again at each use of the
  authority it conveys, so a revoked delegation stops working without a
  reconnect.
- **SERVER-16.** The host gives each event its time, from one clock, when the
  event is admitted, coarsened to one second. Within a space an event's time
  is never earlier than its predecessor's. No constant and no time of
  construction stands in for the clock. After the clock is set back, events
  keep the time of the last commit until the clock reaches it again. The
  clock itself decides whether a fetched value is still fresh.
- **SERVER-17.** A session's state is its principal, its subscriptions, the
  position each subscription was last sent, and its rate buckets. When a
  connection closes, its subscriptions are removed, so demand it held ends.
- **SERVER-18.** A reconnecting client sends, for each subscription, the last
  position it applied and the plans it holds. Of the pattern that the view
  shows, it names only the version that the view shows. The server answers
  with the changes since that position where the change index still holds
  them, and otherwise with the window again. The changes are those of the
  version that runs now, so a client that does not name this version gets
  the window again. To find the changes to a view, the server needs the
  value that each input of the view had at that position. If it does not
  know one of them, it sends the window again.
- **SERVER-19.** Evidence that a person made a gesture is passed through to
  the core as the client supplied it. The host constructs none and fills in
  no default
  ([LABEL-25](08-labels-and-policy.md#the-acting-principal-and-evidence)).

### The sequencer's queue

Each open space has one bounded queue of admitted events. Everything that
writes to the space enters it: a person's event, a rule's event, a sink's
response, a message from another space, an upgrade, and a recovery. There is
no second way to write.

- **SERVER-20.** Admission gives an event its ingress identifier and records
  its retry key, as [Store and commit](06-store-and-commit.md#events)
  specifies, before the event is queued.
- **SERVER-21.** Events of one session run in the order the session sent
  them. Events of different sessions run in the order they were admitted,
  except that they pass an event that waits outside its turn (STORE-94,
  XSPACE-66).
  An event whose turn comes while another space that it reads is in use,
  changes during the read, or cannot be read at the moment, is answered
  `busy`. So is an event that finds the queue full (SERVER-23) or too many
  waiting outside their turn (XSPACE-66), or is over the bound of SERVER-24.
  The session's later events in the event's own space are then answered `busy`
  too, until the session sends the event again, and for at most five seconds
  after its latest `busy`. Those that it sent before the event keep their
  place. Merges and events on a branch do not take turns in this order.
- **SERVER-22.** A turn takes every queued event up to the batch caps of
  SERVER-2 or the first large event behind small ones (STORE-94), admitting or
  deferring an `event` that carries a `sealed_burst` as an atomic two-event pair
  (CLIENT-115, CALL-2).
- **SERVER-23.** When a space's queue is full, the server answers a new
  event with a `busy` outcome that says when to retry. It never drops an
  event without an outcome. A later event of the same session that depends
  on one answered `busy` is also answered `busy` and not refused, so the
  client can send both again in order
  ([CLIENT-24](09-client-and-rendering.md#the-protocol)).
- **SERVER-24.** The server bounds how many events one principal sends to one
  pattern instance per second, at a rate a person can reach
  ([LABEL-59](08-labels-and-policy.md#timing)). Events over the bound are
  held in arrival order, up to a stated count, and then answered `busy`.
  The deployment sets `sender_rate` separately for senders (default 10
  events per principal per second in a space). Its creation policy also
  sets four independent limits on live sender rows
  ([SHARE-25](23-sharing-and-invitations.md)). `sender_rows` defaults to
  1,024 per space and `sender_rows_per_principal` to 64.
  `sender_bytes` defaults to 2 MiB (2,097,152) per space and
  `sender_bytes_per_principal` to 256 KiB (262,144). Each is an optional
  nonnegative integer. Zero leaves no capacity for new sender rows.
  The byte count includes the fixed-width row header and labels, any
  issuer, expiry and occurrence key, and each field ID and encoded value
  before large values are replaced by hashes. Each live row counts its
  full values even when several rows share one stored copy.
- **SERVER-57.** A client that writes in bulk, such as a connector that
  mirrors a store, sends ordinary events that each carry many rows, up to
  the largest event `welcome` states (CALL-30). The bound of SERVER-24
  counts events and not rows or bytes, so such a client stays within a
  rate a person can reach while it writes megabytes a second. There is no
  other path for rows into a space: the core has no entry point for
  importing them, and a bulk write passes the checks, the log, and the
  sync of every other event.
- **SERVER-25.** Input a machine paces is capped before admission: key
  autorepeat, a stream of pointer positions, and events from a guest frame
  ([LABEL-58](08-labels-and-policy.md#timing)). Successive values for one
  field from one session are coalesced to the latest.
- **SERVER-26.** A person's own gesture is admitted as it arrives, and an
  event a rule produces is admitted without shaping (D13).
- **SERVER-27.** Each event produced by a rule or by another space carries a
  causal root and a hop count that the engine maintains (and a local rule
  activation also carries the `(principal, target, client_event_id,
  created_at_ms)` retry record(s) and settled outcome(s) of the session
  event(s) in this space that armed or coalesced into it under
  [VIEW-64](07-queries-views-and-rules.md#rules), so any `outbox` request the
  rule enqueues preserves its initiating caller(s) across a backup restore,
  [EFFECT-8, EFFECT-11](10-effects-and-agents.md), SERVER-48). An event whose
  hop count exceeds the bound is refused with an outcome.
- **SERVER-28.** A rule's pending activations and a space's outgoing
  messages are rows written in the commit that caused them. After a restart
  the server reads them back before it admits anything new for the space.

### Presence

- **SERVER-58.** The server host holds rooms
  ([CLIENT-94](09-client-and-rendering.md#presence)) in memory, outside the
  core, outside every space's queue, and outside the store (DATA-96). For each
  room it holds the latest value of each entry and nothing earlier. It asks
  the core which rooms a subscription reads, and whether the session may read
  each, when the subscription is made, when its window moves, and when the
  space's policy position or grant position advances (CLIENT-21). It asks the
  core once, for each label and field, whether a published value's label flows
  to the field's (LABEL-5), and in the same way whether a session's principal
  may write the field. It decides nothing about a label or a requirement
  itself. It removes a session's entries when the session unsubscribes, when
  the session ends, and when its connection ends, which is when the transport
  reports a close or its own keepalive fails. Presence adds no timer to that.
  A room belongs to the space that holds its field and is held by that space's
  server, and no server relays a room to another. A room with no session is
  dropped. A process that restarts holds no room, and each client publishes
  again when it reconnects
  ([CONN-15](17-connection-and-compatibility.md#keeping-a-session)). A parked
  space has no subscription (SERVER-30), and so no room.
- **SERVER-59.** Presence is bounded so that it slows no stored write and no
  `frame`. The deployment's configuration sets, and `welcome` states, the
  largest presence value, the publications a session may send to one room each
  second, the entries a room holds, and the entries the sessions of one
  principal hold in one room. A publication over the rate is dropped, and the
  next one within the rate carries the latest value. A publication that would
  add an entry over a bound is not relayed, and the server tells that session
  so in a `presence` message. For each receiving session and room the host
  keeps the set of entries that changed since it last sent, and no queue of
  changes. It sends that set no more often than the configured interval, after
  every `frame` that is waiting for the connection, and only when the
  connection can take it. A receiver that reads slowly is therefore sent fewer
  `presence` messages, each with the latest values and every removal, and is
  never disconnected for presence it did not read. What the host holds for a
  receiver is bounded by the entries of its rooms. The relay runs on no space
  worker and takes no lock that a commit takes.

### Compiling

The server compiles the bundles that sessions send it, and the bundles of
releases that its spaces installed
([LIFE-97](13-lifecycle-and-migration.md#saving-a-pattern)). The compiler
is not trusted for what a plan means in either mode below, because the core
verifies every plan before it installs it (D16). The two modes differ in
what the server's own process relies on.

- **SERVER-50.** The server compiles in one of two modes, set by
  configuration. In the _isolated_ mode each compile runs in a child
  process that the server starts for that one compile and that ends with
  it. In the _in-process_ mode a compile runs on a compile worker's thread
  in the server's process. The isolated mode is the default. The
  in-process mode is for a server whose one operator writes every bundle
  it compiles, and for tests. In that mode the server does not compile the
  bundle of a release that came from another server.
- **SERVER-51.** Both modes run the same compiler on the same bytes and
  return the same bytes (PLAN-3). For an isolated compile, the server
  starts its own program at its hidden `compile-worker` entry point.
  This keeps both entry points on one build of `cf`. On Linux the server
  starts `/proc/self/exe`, which names the running program even after
  its file has been replaced or removed. Elsewhere it starts the path
  returned by `std::env::current_exe()`. The child reads the bundle and
  options from its standard input and writes the result to its standard
  output, each in the encoding the `abi` crate defines. It is started
  with an empty environment and with no open file or socket apart from
  those two, and on the platforms the server is deployed on the
  operating system denies it the file system and the network.
- **SERVER-52.** The server checks a bundle's sizes against the limits of
  PLAN-94 before it queues the compile. In the isolated mode the server
  also sets the child a memory limit and a deadline, in processor time and
  in elapsed time, and ends a child that passes either. In the in-process
  mode the bounds are the compiler's own counts (PLAN-94) and a thread
  stack of a stated size. A compile that is ended, and a child that ends
  by a signal, with a failure status, or with a result that does not
  decode, give the session an error result that names the limit or says
  that the compiler failed. Neither changes a space or another compile.
- **SERVER-53.** Compiles wait in one bounded queue and run on the compile
  workers, whose number is configuration. No compile runs on a network
  thread, a space worker, a reader, or the timer, and none runs inside a
  space's turn. Each principal has a bound on its compiles per minute and
  on its compiles in the queue. A compile over a bound, and one that
  arrives at a full queue, is answered `busy` with a time to retry.
- **SERVER-55.** A `save` reaches a space's queue only after its compile
  has reported no error. The compile runs first, on the compile workers.
  The event that follows is admitted as any event is (SERVER-20) and
  holds the compile's result, so a space's turn runs no compiler.
- **SERVER-54.** The host reads only the envelope of a compile's result:
  whether it succeeded, and the length of each part. It sends the
  diagnostics to the session that sent the bundle and to no other, and it
  passes a plan to `install_plan` as it passes any plan.
- **SERVER-56.** The host knows of a root instance, a home space, and a
  wish what this specification says and nothing more. It creates no home
  space and makes no root instance: a person's client sends `create`
  with a genesis that names the root lineage (SPACE-4, SPACE-5), and an
  owner makes the root (LIFE-69). The host names no export, reads none,
  and holds no code for a profile or for any other thing a home offers
  (SERVER-6).

### The directory

The _directory_ is a small database for the whole server. It lets the server
find a space and know when a parked space next needs to run, without opening
that space's file.

```sql
CREATE TABLE spaces (
  space      BLOB PRIMARY KEY,   -- the space's identifier
  path       TEXT NOT NULL,      -- its database file
  generation INTEGER NOT NULL,   -- raised when the file is restored
  next_due   INTEGER,            -- earliest time the space must run, or NULL
  open_mark  INTEGER NOT NULL    -- 1 while the space is open in this process
);
CREATE INDEX spaces_due ON spaces (next_due) WHERE next_due IS NOT NULL;

CREATE TABLE dep_edges (
  consumer_space BLOB NOT NULL,
  source_space   BLOB NOT NULL,
  edge_kind      INTEGER NOT NULL, -- 0 = DerivedExport, 1 = RuleTrigger,
                                   -- 2 = WatchingRule
  export_key     BLOB NOT NULL,
  PRIMARY KEY (consumer_space, source_space, edge_kind, export_key)
) WITHOUT ROWID;
CREATE INDEX dep_by_source ON dep_edges (source_space, edge_kind, consumer_space);
```

- **SERVER-29.** The core decides how a space is opened. The host calls
  `open_space`, or an entry point that implies it, and never opens a space's
  database itself.
- **SERVER-30.** A space parks when it has no subscription, no queued event,
  no turn in progress, and no upgrade under a follow in progress
  ([FOLLOW-17](25-releases-and-following.md#learning-of-a-release)), and has
  been idle for the configured time. Under memory pressure the server first
  asks the core to drop relations nobody reads, then parks the least
  recently used spaces that have no subscription.
- **SERVER-31.** Parking writes the space's `next_due`: the earliest of its
  due rules, its expiries that fire rules, and its space-owned lease
  renewals (peer `RuleWatch` registrations for parked cross-space rules are
  renewed by the host's peer directory timer without waking the space,
  [XSPACE-64](12-across-spaces-and-servers.md)). The timer loads the due
  times at start and wakes a space when its time comes. Parking
  also writes the source and the lineage of each follow of the space, which
  an operator's command reads to wake the spaces that follow a publication
  ([FOLLOW-54](25-releases-and-following.md#learning-of-a-release)).
- **SERVER-32.** A park and a wake are each all or nothing, and a retry sees
  no partial state. A wake that fails because of the space itself, such as a
  database file that cannot be opened, fences the space (SERVER-64). Where
  something else holds the files for a moment, the space stays parked and the
  request gets `busy`.
- **SERVER-33.** `open_mark` is set before a space is opened and cleared
  after its park completes. At start, every space whose mark is set is
  opened, recovered, and has its `next_due` computed again, so a crash
  between a space's park and the directory's write loses no due time.
- **SERVER-34.** Parked spaces that are woken together are woken in
  parallel across the space workers.
- **SERVER-35.** After a park the process holds no memory for the space,
  measured from outside the store.
- **SERVER-60.** Each open space runs one incremental core instance (D50)
  that serves browser sessions and row clients alike (D23). A write from a
  row client updates the open space's memory image in place and never
  retires or resets browser subscriptions. When a batch's sync returns
  (SERVER-11), the host atomically publishes an immutable
  `Arc<PublishedSpaceHead>` holding the space's generation, durable batch
  and partition positions, `policy_pos` and `grant_pos`, persistent
  memory-image root, role snapshot, and exported artifacts with their
  durable `export_rev` counters into a lock-free process table, so
  cross-space readers never wait for the source space's writer turn.
- **SERVER-61.** The host maintains the active cross-space demand graph
  over open spaces ([XSPACE-58](12-across-spaces-and-servers.md)) and
  computes topological ranks over synchronous `DerivedExport` edges alone
  (`0` with no open derived upstream, or one above the maximum rank of its
  open derived upstreams; asynchronous `RuleTrigger` edges are excluded so
  reciprocal cross-space rules never form a rank cycle). When a space
  publishes a head whose `export_rev`, `policy_pos`, `grant_pos`, or role
  snapshot changed, the wave coordinator schedules dirty open consumers
  (including authority-only consumers, XSPACE-57) in rank order: spaces at
  equal rank run in parallel across the space workers (SERVER-1), and
  overlapping upstream commits advance the wave's pinned target position
  together across all dirty paths at each rank barrier (waiting for slower
  dirty branches to reach that target position rather than pairing one
  branch at $p + 1$ with a sibling still at $p$) so a diamond consumer
  evaluates only on exact causally matched cuts.
- **SERVER-62.** `dep_edges` records each cross-space dependency by kind:
  `RuleTrigger` for a space with a rule that reads its own mounted copy of an
  export of the source (and transitively `rule_backed` `DerivedExport` hops
  upstream of a parked `RuleTrigger` consumer, such as $C \to B \to R$),
  `WatchingRule` for a space with a rule whose trigger query reads the source
  itself, and `DerivedExport` for a derived view, wish, or stored foreign handle
  with no downstream rule consumer. When `source_space` commits, the host wakes
  parked spaces that match `(source_space, RuleTrigger)` (so in $C \to B \to R$
  a commit in $C$ wakes $B$ to refresh its export and wake $R$ if triggered) and
  wakes zero parked spaces that hold only non-rule-backed `DerivedExport` edges.
  For a `WatchingRule` edge the commit stores a cause of the rules and does
  not wait for them. The rules of a watching space then run outside every
  wave, once for all the causes from one source that wait: for the last one,
  as VIEW-95 says. They need only the turn of their own space, and that of the
  source for the time of a read. If the source is in use then, or if an
  `agent` call needs exactly the rows of its cause, they are evaluated once
  more with the source's turn. While the host waits for one of the turns that
  an evaluation needs, or for a worker, it holds none of the others for it, so
  a writer in one space does not wait for the work of another. Only if the
  spaces are never free together, the host takes their turns one after the
  other in the order of their identifiers. One evaluation at a time waits for
  the turn of a space, so its next writer waits for at most one, however many
  spaces watch or are watched. These evaluations have workers of their own,
  half as many as the host has for its pages. If an evaluation fails, for
  example because the watching space cannot be opened, the host logs it and
  evaluates the rules again after the default wait
  ([CONN-34](17-connection-and-compatibility.md#connecting-again-and-answers-the-client-does-not-know)). The other
  work of the watching space goes on meanwhile. If somebody changes the watching
  space while its rules wait for a cause, and the rules have to read that
  source again because of it, that person's act takes the place of the cause.
  The `WatchingRule` edges of a rule are the spaces that the server read when
  it evaluated the trigger query last, including the spaces that an instance
  in between reads. They stay when no page is open, and after the server
  restarts. A rule has no edges before its first evaluation. If a source space
  commits between the read and the edge, the host records that commit as a
  cause of the rule. If a source space is in use during the evaluation, the
  host records its last commit as a cause for the person whose act is
  evaluated. In the first of these cases, the rule waits while the source is
  sealed for a move, as for any change of that space (VIEW-95). The host
  stores the number of VIEW-70 with each cause, so it survives a restart. An
  evaluation that could not read every source adds edges and removes none. If
  the server stops without closing a space, or an error closes it, the last
  commit of the space can lack its causes. The host then evaluates the rules
  that read the space and have no cause for that commit. No session caused
  that evaluation and its chain counts anew (VIEW-70), also if the commit was
  part of a longer chain. A stop can therefore lengthen a chain past its limit
  once for each time the server stops at that point. It sends only events that
  run as the creator of an instance, and the answer to a request that it made
  starts no `agent` call. An edge to the Home that a wish reads is not
  recorded yet. A space that returns from another server has no edges for its
  rules until something in it changes.
  When `source_space` is on another server, the directory maintains a
  server-level `RuleWatch` registration without keeping the parked consumer
  space open in memory
  ([XSPACE-64](12-across-spaces-and-servers.md#chains-diamonds-parked-rules-and-membership-across-servers)).
- **SERVER-63.** Operator observability (SERVER-40, SERVER-41) records
  cross-space graph and cold-chain metrics with no row field values:
  per-export hot and parked consumer counts, `export_rev` change rate,
  cold-chain wake depth (`1..=16`), `change_index` catch-up spans,
  `history_floor` misses, and time spent catching up shared intermediate
  hubs during a cold open. Configuration provides `background_catchup`
  (`CF_BACKGROUND_CATCHUP`, default `measure-only`, or `budgeted` with
  thresholds set from those metrics). Under `budgeted`, when an upstream
  commit advances an export on a shared hub that exceeds the configured
  wake-heat and lag threshold and space workers have idle capacity, the
  host queues `1 ms`-budgeted background catch-up turns (SERVER-4) that
  yield to every live user or rule turn, refresh the hub's
  `interface_relation` and `upstream_watermarks` before `history_floor`
  trims past them, and park the hub back to zero memory (SERVER-35).

### Faults

| Fault | What happens |
| --- | --- |
| A handler exhausts its fuel, traps, is refused, or makes a change that the writer running it does not support | The event gets its outcome, and the other events of its batch run. The host is not involved. |
| The core panics during a space's turn | The panic is caught at the entry point. The space's memory is discarded and the space is reopened from its database, which holds the last commit because a batch writes in one transaction. The batch's events are run again one at a time. An event that panics again gets a `fault` outcome and is recorded as poisoned (SERVER-66). |
| The core panics during a read | The read gets a uniform `fault` result. The space is not reopened. |
| A space cannot be opened, or its turn, its recovery, or its maintenance fails with an error, such as a full disk | The space is fenced: its files are closed and it serves nothing. The server reopens it from its files after a delay (SERVER-64), and its clients are told to repeat their requests (SERVER-65). The person whose event causes it waits longer than the others (SERVER-66). |
| SQLite reports corruption | The space is fenced until an operator repairs its files and restarts the server. The server's log names it as damaged. The server repairs nothing by itself. |
| A space exceeds its memory budget | The core drops relations and parks views. If that is not enough, new loads get `busy`. A relation that would not fit in the budget by itself is never loaded, and an operator that needs a pass over it is refused as `budget` ([STORE-84](06-store-and-commit.md#the-memory-image)). |
| An entry into the core runs past the bound its fuel implies | The watchdog records a defect with the request identifier. |
| The compiler's child process passes its memory limit or its deadline, or ends abnormally | The server ends it, and the session gets the error result of SERVER-52. No space is involved. |
| The compiler panics in the in-process mode | The panic is caught on the compile worker, with the same result. A stack overflow or an abort there ends the server process, which is why the mode is not the default (SERVER-50). |
| The host meets an error it does not name | It is reported, with its request identifier, and the request fails. It is not caught and ignored. |

- **SERVER-36.** A fault in one space changes nothing for another space. A
  session that asks for a fenced space keeps its connection and its other
  spaces. If a space fails while a connection has a subscription there, that
  connection closes, and the client connects again and gets its other spaces
  back (SERVER-65). A page that shows a value of a fenced space shows the rest
  of itself, and that value reads as syncing until the space reopens. A client
  sends an event again later if its handler reads such a value: it gets `busy`
  with the delay of SERVER-65. So does an event whose argument gives the
  address of an instance there that the event's own space has not stored yet,
  because the server cannot check that the instance exists. The other events
  run, in the order of SERVER-21, also one that stores a reference which its
  space already has to an instance in the fenced space. The same holds for
  what a pattern wishes for from a fenced home (LANG-114). A subscription to a
  view that can show nothing without that home gets `busy` too, with the time
  until the server tries the home again, and the client subscribes again
  later. An event that already has an outcome gets it at once. An event of a
  `once` call waits for a home that it reads, also while the server parks its
  space or restarts (VIEW-95). A call from another space whose verb reads the
  home of the person who made it waits, and continues when that home has
  reopened. All of this is for a home on the same server.
- **SERVER-64.** A fenced space reopens only through the recovery checks that
  a start of the server runs. If they fail, the space stays fenced. It waits
  before each attempt as CONN-34 says. Only a failed attempt, or a failure in
  work that no person began, makes the next wait longer. After the failure of a
  person's event, that person waits instead (SERVER-66). The server's log
  records each fencing, with its cause, and each
  reopening. It names the space by its redacted identifier, and attempts that
  fail with the same cause add no lines. Reopening a space resumes the queued
  rules that its fence kept from running, with the session of the person whose
  commit queued them while that session lasts. It starts no rule that already
  runs or waits for its budget. It also refreshes each open page in another
  space that waits for one of its values, including a page that reads the value
  through a third space.
- **SERVER-65.** The server cannot tell whether a fenced space holds an event,
  because the turn that failed may have committed it. It answers `busy` with a
  delay to every event, saved pattern, subscription, review, and query, and
  `unavailable` to a resolution. A `busy` signed request does not use its
  sequence number. HTTP requests get status 503 with `Retry-After`. The delay of
  a `busy` lasts until the next attempt of SERVER-64. A damaged space has none.
  Its delay is half of the time since the damage was found, but at least 30
  seconds and at most five minutes. After the space reopens, a repeated event
  that had committed gets its stored outcome (CALL-9), and one that had not
  runs (SERVER-66). An `unsubscribe` has no answer. Fencing a space ends its
  subscriptions, and closes each connection that held one, so that the client
  connects and subscribes again. The space's membership is in the closed files,
  so any signed-in session that names the space gets the same answer.
- **SERVER-66.** One person cannot keep a space closed with events that fail. An
  event _fails_ if its turn ends with an error or a panic, whichever part of the
  server runs it.

  - _The person waits, and others go on._ After an event fails, the server
    answers the events of its principal in that space `busy`, until a wait has
    passed since the space reopened. One count covers all their sessions, keys
    and events there, and the events that rules and calls make from theirs.
  - _The wait is the default (CONN-34) with two differences_, because each
    failure also closes the connections of the others (SERVER-65). Its own part
    doubles up to a minute, and starts again only after ten minutes without a
    failure, counted from the end of the wait, or after the stated time if that
    is longer. Once it has grown past 30 seconds, the connections of the others
    last long enough for their own waits to start again (CONN-27). The stated
    time is ten times as long as the recovery checks took, for a space that
    reopens slowly.
  - _The error of a batch does not show whose event caused it._ Each principal
    with an event in the batch then has their events run alone, until their
    count would start again.
  - _A session's event gets `fault`_ when it fails for the sixth time, or panics
    twice: after a panic it runs again at once, alone. If the reopened space
    holds an outcome of the event, its sender gets that one instead. The server
    records no `fault` if an event of another principal has failed there since
    an event last committed, because the server itself may then be failing.
  - _The counts are in memory_, and start again if they are lost. The server
    reports each failed event and its principal to the router before it, if
    there is one, unless the server itself may be failing. The router keeps any
    count that has to outlast a process or follow a space that moves, and can
    refuse a principal past a limit.

  Over an hour, one principal can thus keep a space closed for at most about a
  tenth of the time. The open page of another person has no connection, or waits
  for the space, for at most about a seventh of it on average. That is about a
  fortieth while the principal's waits are a minute long and the recovery checks
  take less than a second. This does not bound several principals together, for
  whom the router's limits for each address and an operator's block (CONN-23)
  remain, nor an event that ends the server's process.

  Of SERVER-66, only the second run after a panic is built, for an event that
  the browser engine runs. SERVER-62 and SERVER-64 still wait up to 30 seconds,
  with no random part, and longer after each failure until five minutes pass
  without one.
- **SERVER-37.** A `fault` result names no cause to a caller, because the
  cause may depend on data the caller cannot read
  ([LABEL-33](08-labels-and-policy.md#observations)). The cause goes to the
  operator's log.
- **SERVER-38.** A tool that seeds or sets up a space fails when a handler
  it ran fails. It reports success only when every event it sent committed.

### Observability

The counts of work that [Targets and measurement](01-targets-and-measurement.md)
relies on are taken outside the code they measure:

| Count | Where it is taken |
| --- | --- |
| Rows read, pages read, bytes written to the write-ahead log, syncs | The SQLite binding |
| Entries into the core, and bytes passed in and out | The `abi` boundary |
| Messages and bytes sent and received, and sequential round trips per request | The transport |
| Kernel lookups | The kernel's entry |
| Queue depth, wait in queue, batch size, wait on the run queue | The scheduler |
| Memory held per space | The allocator, by space |
| Compiles queued, run, and ended by a limit, with the time and the memory of each | The compile pool |

- **SERVER-39.** Each request's time is split by phase: wait in queue, run,
  check, write, sync, compute deltas, send. The phases come from a monotonic
  clock in the host.
- **SERVER-40.** Counts, phases, fuel, and timings are available to an
  authenticated operator. They are never sent to a session and never visible
  to pattern code
  ([LABEL-34](08-labels-and-policy.md#observations)). `GET /health` tells
  anyone how many fenced spaces wait for another attempt to open them
  (SERVER-64), and how many are damaged. It names no space and no cause.
- **SERVER-41.** A log line or a metric holds identifiers and counts. It
  holds no field value of any row.

### Configuration, deployment, and backup

- **SERVER-42.** Configuration is one file with an override per setting from
  the environment. Every setting has a stated default: the data directory,
  the listen address, the server's keys, the thread counts, the memory
  budget, the idle time before parking, the batch caps, the queue bounds,
  the rates per principal, the tick period, the lease lengths, the compile
  mode, the number of compile workers, the bound of the compile queue, and
  the limits and the deadline of a compile. The launch settings include
  the following. An environment value replaces the file value for that
  setting. A field override applies after the override of its containing
  object, including on a feature reload.

  | Setting | Environment override | Meaning |
  | --- | --- | --- |
  | `listen`, `data_dir` | `CF_LISTEN`, `CF_DATA_DIR` | Listener (default `127.0.0.1:8090`) and private deployment directory |
  | `signing_seed_file`, `server` | `CF_SIGNING_SEED_FILE`, `CF_SERVER_DID` | Path to the required signing seed and optional check on its DID |
  | `static_dir` | `CF_STATIC_DIR` | Browser files, by default the deployment's `public` directory |
  | `dev_origins`, `dev_reload` | `CF_DEV_ORIGINS`, `CF_DEV_RELOAD` | Additional origins for a loopback listener (default empty) and manifest reload (default off) |
  | `host_origins` | `CF_HOST_ORIGINS` | Page origins allowed to load the shell build and open sessions here (default empty). Accepts exact origins and `https://*.<tailnet>.ts.net` on any listener |
  | `authority` | `CF_AUTHORITY` | Public authority when a proxy terminates TLS, otherwise the authority clients reach directly |
  | `features`, `features.offers`, `features.requires` | `CF_FEATURES`, `CF_OFFERS`, `CF_REQUIRES` | Feature policy and the two lists in the signed description |
  | `creation`, `creation_file` | `CF_CREATION`, `CF_CREATION_FILE` | Inline creation policy or, if absent, its file (default `creation.json` under the data directory). It bounds creation without granting membership. |

  Lists and objects use JSON. Session limits, lifetimes, rates and compile
  settings use `CF_` followed by the uppercase setting path with dots
  replaced by underscores, such as `CF_MAX_SESSIONS`,
  `CF_COMPILE_MODE` and `CF_COMPILE_LIMITS_MAX_MODULES`.
  An experimental setting is registered in
  [the registry of experimental options](../../development/EXPERIMENTAL_OPTIONS.md).

  In `host_origins`, `https://*.<tailnet>.ts.net` admits exactly one machine
  label under the named tailnet on the default HTTPS port. Both names are
  lowercase DNS labels. The HTTP response echoes the exact requesting origin.
  The session socket checks the same origin and binds the session to the
  server's authority. Development origins must be disjoint from host origins.

- **SERVER-43.** On disk the server keeps the directory and one database
  file per space. A space is served by one server process at a time.
- **SERVER-44.** A space's database records the format version that wrote
  it. A server refuses a file with a newer format, and upgrades an older one
  in one transaction when it opens it.
- **SERVER-45.** A shutdown stops admission, lets running turns finish and
  sync, parks every space, and exits. A kill at any moment loses no
  acknowledged event.
- **SERVER-46.** A backup of a space is taken at a durable position through
  SQLite's backup interface or a file-system snapshot. Restoring one raises
  the space's `generation`. Sessions, mirrors, and cached label translations
  that hold a position of an earlier generation are told to start again. A
  backup is deleted when it is older than the retention time for backups,
  which the deployment states. What a person removed is gone from every copy
  of the server after the history window (STORE-64) and this time together.
  If an open branch keeps the history that holds it, both times begin when the
  branch ends.
- **SERVER-47.** A restored file can be older than what the space did after
  the backup: effects that left, grants and revocations, claims that were
  consumed, and identifiers that were handed out. A restored space stays
  closed to reads, to events, and to the dispatcher until SERVER-49 has
  reconciled it.
- **SERVER-48.** The directory keeps a _restore journal_ for each space. Its
  entries only grow in number, with two exceptions. The end of an effect
  attempt takes the place of the attempt's reservation, which it repeats. The
  attempts of an old request are removed, as described below. The entries hold
  the things a restored file must not forget: every
  change to the monotone plane of
  [LABEL-51](08-labels-and-policy.md#grants-and-revocation) (a grant, a
  revocation, a change to the access-control list, a consumed claim) together
  with the `(principal, target, client_event_id)` retry record and settled
  outcome of each session event in that batch that made one, the reservation
  (including every originating session event retry record and settled outcome
  carried from `outbox` across direct handler writes and local rule firings,
  SERVER-27, [EFFECT-8, EFFECT-11](10-effects-and-agents.md)) and
  the egress record of every effect attempt, the bound of every reserved
  block of ingress identifiers (STORE-13), and the space's monotonic highest
  forced-restore gap generation `journal_gap_gen` preserved in the directory
  across file replacements. An
  entry is written and synced after the space's own transaction is durable,
  and before the batch is acknowledged, any confirmed subscriber delta or
  cross-space head of the batch is released, an effect it reserved is sent,
  or an identifier of the block is handed out. A batch that changes none of
  these writes nothing to the directory. After a crash between the two syncs
  the space holds an entry the journal lacks, and opening the space appends
  it. A second file, the checkpoint, holds the history of members and of
  followed spaces, the revocations and the bounds, and how many entries of
  each kind there are, so that a journal that lost some does not pass for a
  complete one. What the
  directory writes for an attempt does not grow with the attempts before it.

  A request is old when it has ended and it expired longer ago than the
  deployment sets, 30 days by default. The attempts of such a request are
  removed together. A space with a connector does so when it opens, and once a
  day while it sends requests, in pieces of at most 100 requests or about 4 MiB.
  While more are left, each turn that sends requests removes a piece. The retry
  records of its session events stay, so a client that sends one of them again
  still gets the first outcome. The checkpoint names the time up to which
  attempts were removed, and the space does not write those back. If the entries
  are lost while old requests are still left in them, the count shows the loss
  and the space does not open by itself (SERVER-49). An attempt whose request
  the space does not hold stays, because the journal does not know when its time
  is over.
- **SERVER-49.** Restoring a space raises its generation and then applies
  the journal to the restored file. Each plane entry and journaled `events`
  retry record the file lacks (from monotone-plane commits and from reserved
  effect attempts, including ordinary verbs that enqueued an outbox request
  directly or through a local rule firing that reached step 3 of EFFECT-11)
  is written, so a revocation made, a claim consumed, and the
  settled outcome of any reviewed or dispatched-effect event committed after
  the backup hold again (both a redelivery under STORE-15 and `outcome` under
  [CALL-18](20-invocation-and-outcomes.md) return that settled outcome in
  the new generation without minting a new ingress identifier or sending a
  second effect). Each attempt the journal shows as reserved or
  recorded is handled as [EFFECT-12](10-effects-and-agents.md) handles an
  attempt it finds, so nothing that left is sent again. The ingress bound is
  raised to the journal's. A space restored with no journal, or with a
  journal older than its file, opens only by an operator's decision, which
  advances the directory's monotonic `journal_gap_gen = max(journal_gap_gen,
  new_gen)` before opening; every restore writes the directory's current
  `journal_gap_gen` (if any) into the restored file's `meta` before the space
  opens, so restoring an older pre-gap backup again with a newer journal
  still preserves the gap for `first` (CONN-16) and `outcome` (CALL-18).
  A space whose journal counted more effect attempts than the journal and the
  file together still hold does not open either while a connector is
  configured: a request that already left could be among those that the file
  shows as pending.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A request field chooses the principal an event runs as | SERVER-13, SERVER-14 | T-SERVER-1 | B-093, B-109 |
| A function is sent, decoded, and verified again on every call | SERVER-5 | T-SERVER-3 | B-094, A-021 |
| The host crosses into the core once per row | SERVER-5 | T-SERVER-3 | A-012, A-020 |
| Setup code catches a handler's failure and reports success | SERVER-38 | T-SERVER-12 | B-095 |
| A subsystem is listed as built while the running server never calls it | D17, and the plan's rule that a slice runs end to end | T-SERVER-13 | C-137 |
| Every event carries the time the runtime was constructed, or a constant | SERVER-16 | T-SERVER-9 | C-138 |
| A rule's pending work is held in memory, is lost or renumbered after a restart, and its cascade depth is whatever a caller says | SERVER-27, SERVER-28 | T-SERVER-10 | C-139, C-143 |
| The host matches a column, a role, or a layout by a literal name from one application | SERVER-6 | T-SERVER-11 | C-140, A-022 |
| Spaces described as parallel actors are objects called in a loop, with no queue, no turn, and no eviction | SERVER-1 to SERVER-4, SERVER-30 | T-SERVER-2, T-SERVER-7 | C-142, A-164 |
| One space's long work stalls every other space on the same worker | SERVER-2, SERVER-3, SERVER-4 | T-SERVER-2 | A-035, A-063 |
| A target that assumes parallel workers is reported from a run on one thread | SERVER-7, SERVER-34 | T-SERVER-7 | A-066, A-260 |
| A caller opens the store before the engine, and the engine takes a slower wake path | SERVER-29 | T-SERVER-7 | A-010 |
| A passing failure, such as a full disk, makes a space unusable until the server restarts, or makes a client report a committed event as failed | SERVER-64, SERVER-65 | T-SERVER-19 | |
| One person's events that fail each time keep a space closed for everybody | SERVER-66 | T-SERVER-20 | |
| A failed wake leaves a space half open | SERVER-32 | T-SERVER-7 | A-016 |
| A parked space still holds megabytes of operator state | SERVER-35 | T-SERVER-7 | A-018 |
| A message's reported size is an estimate that differs from its encoding | SERVER-9 | T-SERVER-4 | C-146 |
| A second path writes to a space without its checks | "The sequencer's queue", SERVER-20 | T-SERVER-10 | B-106 |
| A restored snapshot replays an effect that already left | SERVER-47 to SERVER-49 | T-SERVER-14 | A-048, D-025 |
| A restored snapshot holds a grant that was revoked after the backup, or a claim that was consumed after it, and a new session is decided against that state | SERVER-47 to SERVER-49 | T-SERVER-14 | D-001 |
| Startup pulls optional code onto the path of the first screen | SERVER-8, and the size budgets of module 09 | T-SERVER-15 | A-064 |
| An open space runs two evaluators—an incremental one and a stateless SQLite rebuilder—or retires the warm engine when a row client commits | SERVER-60, D50 | T-SERVER-18 | |
| A commit in a popular space wakes thousands of parked spaces that hold only derived views, or a diamond wave evaluates its join space twice | SERVER-61, SERVER-62 | T-SERVER-18 | |
| Background pre-warming of parked intermediate spaces starves live turns, retains heap after finishing, or logs row values in telemetry | SERVER-4, SERVER-35, SERVER-41, SERVER-63 | T-SERVER-18 | |

## Tests

- **T-SERVER-1. Principal.** Through the socket: a session with a bad
  signature is refused. A replayed handshake is refused. A message that
  names another principal in any field is run as the session's principal or
  refused. A session whose delegation is revoked is refused at its next use.
- **T-SERVER-2. Fairness.** With 93 spaces open, one space is sent events
  whose handlers use their whole fuel, without pause. The 95th percentile of
  a durable event in each other space stays within a stated multiple of its
  value with the busy space idle. The same holds while one space runs a
  migration.
- **T-SERVER-3. Entries.** A counter at the `abi` boundary shows one entry
  per batch, per read, and per tick, at 1 and at 1,000 rows. The bytes
  passed in for 1,000 calls of one handler contain its function zero times.
- **T-SERVER-4. Encodings.** Every message kind is encoded and decoded, and
  its reported size equals its encoded length, including a row that holds a
  string of 100,000 characters.
- **T-SERVER-5. Queue bounds.** A full queue answers `busy` and loses
  nothing: every event sent has an outcome. One principal sending on a fixed
  schedule faster than a person can is held to the bound, while a hundred
  gestures from ten principals pass without delay. A session sends two
  events that read a space in use. Both are answered `busy`, even if the
  space becomes free between them, and both commit once, in order, after the
  session sends them again.
- **T-SERVER-6. Slow session.** One session stops reading. Commit latency
  for the others does not change, and the slow session receives a
  resynchronization when it reads again and then shows the current rows.
  While the server cannot yet send a change to one session, the session
  that made the change gets its outcome.
- **T-SERVER-7. Parking.** An idle space parks after the configured time,
  and memory for it returns to zero by measurement. A rule due in a parked
  space fires at its time with no other space's file opened. One hundred
  parked spaces wake in parallel on the configured workers. A crash between
  a park and the directory's write, and a failure injected in the middle of
  a wake, each leave a state from which the next open succeeds.
- **T-SERVER-8. Containment.** A panic injected in the core for one space
  leaves other spaces' latencies and results unchanged. The space reopens at
  its last commit. The event that caused the panic is refused on its second
  attempt and the rest of its batch commits.
- **T-SERVER-9. Clock.** Events admitted an hour apart carry times an hour
  apart. No event carries the process's start time. When the system clock
  steps backward, event times in a space do not decrease.
- **T-SERVER-10. One commit path.** A rule's event, a sink's response, and a
  message from another space each appear in the event table with an ingress
  identifier and an outcome, and each is refused when the same write sent by
  a session would be. After a kill, pending rule activations and outgoing
  messages are present and keep their identifiers.
- **T-SERVER-11. No application names.** The check of SERVER-6 fails when a
  pattern's relation name, or the name of an export that a pattern
  wishes for, is added to a host source file. Two home spaces whose
  geneses name different root lineages are both served, and a wish
  reads each one's root, with no host source and no configuration
  changed. A session of a person who has created no home space creates
  none.
- **T-SERVER-12. Setup.** A seed whose third handler is refused makes the
  setup tool exit with an error that names the event.
- **T-SERVER-13. Reachability.** For each entry point and each message kind
  this specification names, an end-to-end test through the socket exercises
  it. A build step lists public items of the core that no entry point
  reaches.
- **T-SERVER-14. Restore.** A space is backed up. It then receives events
  (including an ordinary non-reviewed verb whose only write enqueues an
  outbox request, and an ordinary `addMessage`-style verb whose row write
  fires a local rule in a later batch that enqueues and dispatches an outbox
  request, with both callers' acknowledgments dropped),
  sends an effect, has a grant revoked, has a one-use claim consumed, and
  gives out a reference to a row created after the backup. It is restored.
  Its generation is higher and an old session is told to start again. No
  read and no event is accepted before the journal is applied. Afterward
  no effect is sent a second time (including when the callers reconnect and
  query `outcome` or retry both the direct-outbox verb and the
  rule-triggering verb, each receiving the restored `Settled` outcome with
  one send recorded at the sink), a new session of the revoked
  principal is refused, the claim cannot be used again, and a row created
  at the same site does not get the identifier the earlier reference
  names. A restore with the journal removed does not open without an
  operator's decision; when opened by operator decision, `journal_gap_gen`
  persists in the directory so a later journaled write followed by restoring
  the original pre-gap backup a second time with the newer journal still
  reports `journal_gap_gen` and keeps missing pre-gap keys `Unknowable`.
  A second request is sent, answered and removed from the journal as old. The
  active file is lost. A restore from a backup that shows the request as pending
  ends it as expired, and the sink records one send.
- **T-SERVER-15. Kill.** The process is killed at random moments under load.
  After each restart every acknowledged event is present, no event is half
  applied, and no ingress identifier is reused.
- **T-SERVER-17. Presence under load.** Two hundred sessions in one room each
  publish thirty times a second while another session commits events. The
  commit latency and the time to a `frame` equal, within the error of the
  measurement, those of a run with no presence. One receiver stops reading for
  ten seconds: it is not disconnected, the memory the host holds for it does
  not grow, and when it reads again it is sent one message with the latest
  value of each entry and each removal. A session over the rate has its excess
  dropped and its latest value relayed. An entry over a room's bound is not
  relayed, and its session is told. Stopping a client's process without
  closing its connection removes its entries for the others when the
  transport's keepalive fails. No byte of a presence value is in the
  space's file, in its batch log, or in a backup taken during the run. After
  the server restarts, the clients reconnect and the room fills again with
  no event.
- **T-SERVER-16. Compiling.** One bundle compiled in the isolated mode and
  in the in-process mode gives the same bytes. A build of the compiler
  that opens a file, opens a socket, reads an environment variable,
  allocates past the memory limit, loops without end, and ends by a signal
  is run as the child, once for each. Each attempt fails or is ended, the
  session receives the error result, and the server serves its next
  request. With 93 spaces open and the compile queue kept full of the
  largest bundle the limits allow, the 95th percentile of a durable event
  in each space stays within the multiple T-SERVER-2 states. A principal
  over its bound is answered `busy` while another principal's compile
  runs. No session receives the diagnostics of a bundle another session
  sent.
- **T-SERVER-18. Unified space engine, wave scheduling, and cold-chain
  telemetry.** A browser session and a row client subscribe to and write
  the same open space: both share one memory image, no subscription is
  reset, and cross-space reads of the space's published head proceed while
  a slow batch is running without waiting for the space's writer turn. One
  upstream space $C$ has a hot diamond ($C \to \{B_1, B_2\} \to A$), two
  parked `RuleTrigger` consumers, and 2,000 parked `DerivedExport`
  consumers: a commit in $C$ wakes the two `RuleTrigger` spaces, opens
  zero of the 2,000 `DerivedExport` files, and runs $A$ once after $B_1$
  and $B_2$ run in parallel. When both $B_1$ and $B_2$ project $C$'s
  monotonic counter and two rapid commits in $C$ advance $B_1$ to $p + 1$
  while $B_2$ is held at $p$, every frame emitted by $A$ shows equal
  counters from both branches (never $(p + 1, p)$ or $(p + 1, p - 1)$),
  reciprocal `RuleTrigger` edges alongside a `DerivedExport` edge form no
  rank cycle, and in a parked chain $C \to B \to R$ where $R$'s rule watches
  $B$'s derived export with `background_catchup = measure-only`, a commit in
  $C$ wakes $B$ and fires $R$'s rule once before both re-park. Opening a
  cold 3-hop chain records wake
  depth, delta spans, and hub catch-up time in operator metrics with zero
  row values; switching `background_catchup` to `budgeted` refreshes a
  shared parked hub during idle capacity without exceeding `T-SERVER-2`
  fairness bounds and returns the hub's memory to zero on re-park.
- **T-SERVER-19. A failed turn.** An event is sent while its space cannot write
  its journal. It gets `busy`, and when the cause has passed the same event
  commits once. Another event fails after its commit. It gets `busy`, and when
  the space has reopened the same event gets the outcome of the first commit,
  with no second batch. While a space is fenced, each kind of request is told to
  try again. A space whose recovery checks keep failing stays fenced, and one
  that SQLite reports as damaged is not tried again and asks its clients to wait
  longer and longer, up to five minutes. A rule whose source failed after its
  commit fires once when the source has reopened, and a rule that waits for its
  budget keeps its principal when an unrelated space reopens. A session asks for
  a space whose database file cannot be opened. It is told to try again, and
  keeps its other spaces. Twenty sessions that ask for it cause one attempt for
  each delay. A page that lists a value of that space with others shows the
  others, and shows that value when the space has reopened. An event that stores
  a reference to an instance there commits meanwhile, and one that reads a value
  there gets `busy`. A page offers to make something where the person's home has
  none. While the home cannot be opened, the page offers nothing, the event that
  would make it gets `busy`, and an event that does not read the home commits.
  After the home has reopened, the same event finds what the home has and makes
  nothing. An event of a `once` call that reads the home is sent then, with
  nobody connected in between. A call from another space whose verb reads the
  caller's home gets its outcome then too, without being sent again.
- **T-SERVER-20. Events that keep failing.** For an hour of a clock that the
  test controls, two devices of one person send events as fast as they may, and
  each event is made to fail. Others keep a page of the space open in the
  browser and in the command line. The space is closed, and each of these pages
  is without its live view, for no larger share of the hour than SERVER-66
  states. This also holds when the recovery checks take one second and ten, and
  when the person stops each time until their count starts again. While the
  person's waits are a minute long, each page connects again after its first
  wait and shows what was committed meanwhile. Events of others commit
  throughout, and so do the person's events in another space. The same holds for
  a handler of a page, an exported verb, a grant of a role and a rule that the
  events start, for panics, and when each event shares its batch with somebody
  else's. One event that always fails gets `fault` after its sixth failure and
  changes no row. One whose turn fails after its commit gets its stored outcome
  each time, and its sender waits all the same. While the space's database takes
  no write, no event gets `fault`, and each commits once afterwards. No other
  person's session receives anything that names the person or the event. Only
  the part about the second run after a panic is built.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) defines the compiler the
  host runs, the bundle it reads, and its limits.
- [Core execution](04-core-execution.md) defines the entry points the host
  calls and the fuel that bounds each entry.
- [Store and commit](06-store-and-commit.md) defines admission, the batch,
  durability, parking, and recovery.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines rule
  triggers, budgets, and coalescing. The host gives rules a queue and a
  timer.
- [Labels and policy](08-labels-and-policy.md) defines the acting principal,
  the timing rules the queue applies, and what an operator alone may see.
- [Client and rendering](09-client-and-rendering.md) defines the client
  protocol's messages.
- [Effects and agents](10-effects-and-agents.md) defines connectors, which
  the host starts and feeds from the outbox.
- [Across spaces and servers](12-across-spaces-and-servers.md) defines
  messages between servers, which use this transport's framing.
- [Lifecycle and migration](13-lifecycle-and-migration.md) defines the
  tools that connect as sessions.

## Open questions

- **Endpoints at first release.** D15 is ruled. The server runs in its own
  process and reaches services outside spaces through connectors. Which
  existing endpoints must that process serve at first release?
- **Pipelining batches.** SERVER-3 lets one batch of a space sync at a time.
  Running the next batch on the sequenced state while the previous one syncs
  would raise throughput. Nothing may read that sequenced state before it
  is durable (XSPACE-14). Whether it is needed is decided by measurement.
- **The transport between servers** uses this framing over a mutually
  authenticated connection. Whether that connection is TCP with TLS or QUIC
  is not decided.
- **Which server holds a space.** An address names the deployment that
  holds a space ([ADDR-3](18-addresses.md#the-authority)), and a
  deployment routes inside itself
  ([CONN-12](17-connection-and-compatibility.md#opening-a-session)).
  Moving a space between deployments is not specified.
- **Services that are not about a space.** D15 leaves them where they
  are. Which of them the deployment serves at its first release, and under
  which credential, is a question of
  [the decision register](decisions.md#open-owner-questions).
- **The numbers.** The batch caps, the queue bound, the hop bound, the idle
  time, and the per-principal rate are configuration with no chosen
  defaults yet.
