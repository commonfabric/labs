# Across spaces and servers

Module 12 of [the runtime](README.md). It specifies how a plan
in one space reads and writes another space, on the same server and on
another one: snapshot reads, the two commits a cross-space rule needs,
mirrors and their leases, remote stages, the freshness fence, the contract
checked when an input is bound, how labels cross, what is pushed to the
source, and what a revocation does. Review it with knowledge of multi-space
and multi-server behavior.

## Scope

Servers exchange viewer reads through [`cf-peer/1`](#messages-between-servers).
[Following a publication](25-releases-and-following.md#across-spaces-and-servers)
uses a separate link for releases and their material. Neither link offers
leased query mirrors, remote stages, membership leases, commit fences or rule
watches. The requirements for those mechanisms below apply only to a design
that implements them. They are not capabilities a caller can request.

A plan reads another space through a reference backed by a grant
([Data model](05-data-model.md)). The query is the same wherever the other
space is. This module says where its rows come from and what is checked on
the way.

Whether a grant permits a read is decided by the kernel
([Labels and policy](08-labels-and-policy.md)). This module states no rule
about that decision. The items that change what CFC decides are in
[Rulings needed](#rulings-needed).

## Design

### What a source can answer

A read of another space ends in one of three ways, and the three stay
distinct through every layer up to the consumer's plan:

| Result | Meaning |
| --- | --- |
| Rows | The source answered. Zero rows means the source holds none. |
| Refused | The source or the kernel refused: a contributor is withheld under a strict row-set read, or the reader has no role in the space. A space that never existed and a deleted space give this result too ([ADDR-15](18-addresses.md#resolution)). |
| Unavailable | There is no source to ask: the binding is missing, the lease has lapsed, or the server cannot be reached. |

- **XSPACE-1.** A refusal reaches the consumer as a refusal, and an
  unavailable source as unavailable. Neither is turned into zero rows
  ([LABEL-43](08-labels-and-policy.md#row-set-reads)).
- **XSPACE-2.** The row mode of a read and whether the consumer needs a
  complete answer travel with the request. A consumer that asks for a
  complete answer gets rows only when the source can establish completeness.
  A consumer accepts a partial answer only when its plan declares the input
  as optional enrichment and the source's schema permits `skip`.
- **XSPACE-3.** A check on a join across spaces reads the policy of the
  relation that is joined in, and not that of the relation the join starts
  from.

### Reads across spaces

On one server, a query reads the other space's rows from a snapshot root at
a stated durable position ([Store and commit](06-store-and-commit.md)).

- **XSPACE-4.** The read runs under the reader's own principal and grant. It
  puts no event in the other space's queue and copies no rows between the
  two spaces.
- **XSPACE-5.** The grant is evaluated at each read against the granting
  space's current durable state
  ([LABEL-52](08-labels-and-policy.md#grants-and-revocation)).
- **XSPACE-6.** A read depends on the role of the viewer in the space
  ([SPACE-10](21-spaces-and-membership.md#members-and-roles)) and the
  label of the row. The source space checks the role and the kernel checks
  the label, even for a reference on a page elsewhere. This covers the
  first rows, the target rows of a join, and the changes sent after a
  cursor.
- **XSPACE-7.** The part of a query that runs against another space is a
  sub-plan the compiler emitted and the plan verifier checked, evaluated by
  the same executor as a local view. It is never a hand-built descriptor,
  and nothing executable crosses between spaces except a handle to an
  installed function.
- **XSPACE-8.** A query over many spaces issues its reads together. A space
  parked on disk is read through the wake path, and the wakes run in
  parallel.
- **XSPACE-56.** A stored reference into another space (DATA-16) is read
  at each use as the reader of that use: the viewer in a view, and the
  acting principal in a handler and in a rule (XSPACE-4, DATA-11). Each
  reference has its own result. In a list whose rows each hold a
  reference into a different space, a column read through one row's
  reference is unavailable for that row alone, with that row's reason,
  and a guard on the column (LANG-92) is how the list shows an entry
  that cannot be opened. A filter, an order, or an aggregate over such a
  column is a row-set read, and VIEW-82 decides it. A reader with no
  role in the space, a space that never existed, and a deleted space
  give one result: `refused`, with no kind and no message
  ([ADDR-15](18-addresses.md#resolution), VIEW-83). No pattern tells
  the three apart. A source that is not loaded or cannot be reached
  reads as `syncing`. A handler that reads through the reference is not
  run while the target is unavailable (VIEW-84), and a handler that only
  stores, passes, or compares the reference reads nothing and runs
  (DATA-14). `principalOf` over the reference reads the label of the row
  it names, even across the boundary (LABEL-7, LANG-123).

### Multi-hop derivations and parked catch-up

Derived reads compose across spaces in chains and diamonds ($C \to \{B_1,
B_2\} \to A$) through wishes, stored instance and row references, and
cross-space queries (D51).

- **XSPACE-57.** Each exported output, wished export, and referenced
  interface row in a space's published head
  ([SERVER-60](11-server-host.md#the-directory)) carries a durable monotonic
  `export_rev` (STORE-87) that advances whenever its value, availability
  reason, or canonical label record changes, alongside the head's
  `policy_pos`, `grant_pos`, and role snapshot. Every derived hop also
  tracks the transitive set of `authority_spaces` referenced by its inputs
  and carried labels. A commit in space $C$ schedules zero downstream work
  in a consumer only when every subscribed `export_rev` and the
  `(policy_pos, grant_pos)` and role snapshot of every `authority_spaces`
  dependency are unchanged.
- **XSPACE-58.** An open space $B$ holds a demand lease on an upstream
  space $C$ while $B$ has a local subscriber, an armed rule reading $C$,
  or a downstream open space $A$ holding a demand lease on $B$
  ([VIEW-40](07-queries-views-and-rules.md#demand)). When $A$'s last
  consumer leaves and $A$ parks, non-rule-backed transitive demand leases
  release in reverse topological order so idle intermediate spaces park as
  well (while any chain upstream of a parked `RuleTrigger` consumer retains
  its `rule_backed` directory registration under SERVER-62 on its own server).
  While hot, a wave originating at $C$ propagates in topological rank order
  over synchronous `DerivedExport` edges (SERVER-61), evaluating each dirty
  space against a causally consistent cut of upstream heads so a diamond
  consumer $A$ never emits an intermediate glitch frame seeing $B_1$
  updated without $B_2$.
- **XSPACE-59.** Multi-hop derived reads across spaces are bounded by
  `MAX_DERIVATION_HOPS`, fixed at `16`. Adding or retargeting a derived
  dependency edge that creates a cycle or exceeds `16` hops marks that
  foreign input `Unavailable` with reason `Error` (VIEW-79, VIEW-80) at
  once, without recursion or waiting. The same number limits how many
  instances and sub-patterns one read has open inside each other, below its
  page or below an instance that its event names. Each of them counts as one,
  whether the read draws it or takes a value from it, and whether it is in the
  same space, in another space or on another server. A sub-pattern that the
  browser draws from the rows of its page opens no read. The limit protects the
  stack of the thread that evaluates, because every level uses part of it. A
  reference, a wish or a part that closes a cycle or goes past the limit is
  unavailable to its reader in the same way, and what surrounds it stays. Where
  an instance takes some of its fields from another one that the limit leaves
  out, only these fields are unavailable.
  A read can use the result for an instance again on every path that would
  give the same result. A cycle or the number of levels that are left can make
  results differ. A read does not follow the references of an instance to
  others in its space if the values that its reader takes do not depend on
  them. A read follows at most 16,384 references of instances other than its
  page, also counting those that lead to a result it uses again. A reference
  beyond that is unavailable with reason `Error`. A read that uses results
  again shows at least what it would show without that, with the same values.
  How much more it shows is not promised.
- **XSPACE-60.** Parked spaces with only non-rule-backed `DerivedExport`
  edges stay parked when an upstream space commits (SERVER-62). When a
  parked consumer $A$ wakes at the head of a cold chain $C \to B \to A$,
  the host opens any parked upstream spaces in parallel in read-only mode
  (XSPACE-8, STORE-90) and catches up in topological order against each
  space's `upstream_watermarks` (STORE-87) (carrying in a one-shot `once`
  wave a request-local `TransientExportDelta` map so downstream hops see an
  upstream hop's unwritten transient changes), evaluating these conditions in
  order:
  1. If `source_gen` differs from `watermark.source_gen` (SERVER-46), drop
     cached label translations for that source (XSPACE-44) and refresh the
     export from the source's current indexes.
  2. Compute `upstream_transient_dirty` (whether this `once` wave produced a
     `TransientExportDelta` for that upstream input), `durable_row_changed =
     (source.space_pos != watermark.source_space_pos || source.export_rev !=
     watermark.export_rev)`, `row_changed = (durable_row_changed ||
     upstream_transient_dirty)`, `clock_changed = (watermark.next_clock_ms <=
     now_ms)`, and `auth_changed =` whether any `(space, generation,
     policy_pos, grant_pos)` entry in `watermark.authority_deps` differs from
     current authority state (including transient upstream authority updates
     in the wave). If none of `row_changed`, `clock_changed`, or
     `auth_changed` holds, zero rows are read and the consumer's durable
     `interface_relation` rows (VIEW-77, VIEW-86) are current (even if
     unrelated user-partition batches in the source advanced `history_floor`
     past `watermark.source_batch`).
  3. If `durable_row_changed` holds and `watermark.source_batch <
     source.history_floor` (STORE-64, STORE-67, checked independently of
     `upstream_transient_dirty`), if `durable_row_changed` holds and a bound
     index was named only after the watermark or not at all (STORE-95), if an
     upstream `TransientExportDelta`
     carries a full export refresh, or if `clock_changed` crosses a date- or
     time-bucket boundary (VIEW-31) that the `expiry` index alone does not
     enumerate, refresh the export from the source's complete current wave
     export state (its current durable indexes with any
     `TransientExportDelta` from this wave already applied).
  4. Otherwise apply every active invalidation in order: when
     `durable_row_changed` holds, seek `change_index` in
     `watermark.source_space_pos ..= source.space_pos` for bound key ranges
     (VIEW-58) first to bring the consumer's baseline to the source's
     current durable state, and then when `upstream_transient_dirty` holds,
     apply the upstream hop's in-memory `TransientExportDelta` on top of
     that caught-up baseline (instead of seeking the upstream hop's
     unwritten SQLite `change_index`); seek the source's `expiry` index in
     `watermark.next_clock_ms ..= now_ms` (VIEW-38) when row expiry triggered
     `clock_changed`; and reevaluate clearance and `LABEL-110` / grant checks
     over the consumer's derived rows and carried labels when `auth_changed`
     holds (even with zero `change_index` entries). Under sustained demand (a
     maintained `subscribe` without `once`, a rule wake, or SERVER-63's
     budgeted hub turn), the consumer promotes to writer mode once to commit
     updated derived rows and `upstream_watermarks` while leaving the
     read-only upstream source at zero syncs; under a one-shot `read` or
     `subscribe` with `once` (READ-10, VIEW-10), catch-up and watermark work
     run transiently in read-only mode across the whole chain with zero
     durable catch-up writes and zero syncs (emitting any changed export rows
     as a `TransientExportDelta` to the next hop and discarding all
     transient wave state on return), apart from a `skip` read that drops a
     withheld contributor and owes a durable audit record under VIEW-10 and
     LABEL-84, which promotes only the space owing the audit record onto the
     durable-event path before returning.
- **XSPACE-61.** Retargeting a dynamic wish or updating a row's cross-space
  reference decrements the incremental handle reference count (VIEW-92) on
  the old target, releasing its demand lease at zero, and mounts the new
  target's published export with its link-carried label and supplier
  integrity (DATA-12, LABEL-46). Revoking membership, a grant, or a
  delegation in $C$ advances $C$'s `grant_pos` (or `policy_pos`) and
  propagates an authority invalidation along every hot derived or
  `authority_spaces` hop ($C \to B \to A$), even when $C$'s exported row
  values and member roles are unchanged: each hop invalidates memoized
  clearance and `LABEL-110` checks for affected viewer classes (VIEW-37),
  recomputes affected outputs to `Unavailable` with reason `Refused`
  (XSPACE-51, XSPACE-56) without touching unaffected viewer classes, and
  removes withheld rows from open subscriptions on the next frame tick
  (CLIENT-21).

### Chains, diamonds, parked rules, and membership across servers

A viewer's stream carries the path of a derivation. A path that repeats a
space or crosses more than sixteen spaces is unavailable before the consumer
opens another stream (XSPACE-59, XSPACE-62). A parked rule keeps its local
dependencies under [SERVER-62](11-server-host.md). It has no registration
on a peer.

The parts of XSPACE-62 to XSPACE-65 and T-XSPACE-18 that require leased
mirrors or peer registrations do not apply to either link. The store keeps
the generation of an occurrence (XSPACE-64) independently of how servers
communicate.

- **XSPACE-62.** Multi-hop derived exports, wishes, and stored foreign
  references span three or more servers through chained leased mirrors and
  durable `interface_relation` mounts (XSPACE-27, VIEW-77), whereas an
  unmirrored one-shot query remains bounded to one remote stage (XSPACE-29,
  XSPACE-30). Every `LeaseRequest`, remote-stage request, and `PathUpdate`
  (sent when a new downstream consumer attaches to an already-open shared
  mirror, paired with `PathRelease` when that consumer leaves) carries the
  active consumer spine `visited_path` (at most `16` `SpaceId` entries).
  Every `Lease`, delta header, and `TopologyUpdate` (sent when a retarget
  changes upstream topology even at unchanged depth and output rows)
  reports `max_upstream_hops` (`0..=16`), `origins_complete`, and
  `upstream_origins` (up to `MAX_TRACKED_ORIGINS = 64` `(SpaceId,
  generation, position)` entries). When intermediate space $B@S_2$ requests
  or updates an upstream mirror on $C@S_3$ for a downstream spine, $S_2$
  appends $B$ to `visited_path`. A hop is refused at once, and the consumer
  marks that foreign input `Unavailable` with reason `Error` (VIEW-79,
  VIEW-80), whenever the target space appears in `visited_path` or
  `visited_path.len() + max_upstream_hops` exceeds `MAX_DERIVATION_HOPS`
  (`16`, XSPACE-59), including when a dynamic retarget closes a
  cross-server cycle.
- **XSPACE-63.** Across servers, a consumer never blocks indefinitely on a
  slow or unreachable peer (XSPACE-25, XSPACE-56). To coalesce cross-server
  diamond waves ($C@S_1 \to \{B_1@S_2, B_2@S_3\} \to A@S_4$) under normal
  link skew without sacrificing liveness, each pushed mirror delta carries
  its wave's causal-origin stamp `(origin_space, origin_gen, origin_pos)`
  when driven by an upstream commit. When consumer $A@S_4$ receives a delta
  carrying `(origin_space, origin_gen, origin_pos)` and holds another
  current mirror whose `upstream_origins` lists `(origin_space, origin_gen)`
  at an earlier position (where `origins_complete` holds or `origin_space`
  is among the 64 tracked origins), $S_4$ holds $A$'s recomputed delta in
  an arrival-relative coalescing window of `16 ms` from that first delta's
  arrival timestamp at $S_4$: as soon as the sibling mirror reaches `>=
  origin_pos` or that `16 ms` arrival window expires, $A$'s delta becomes
  eligible for delivery on the next periodic `16 ms` frame tick of LABEL-54
  (bounding total hold at $S_4$ to at most `16 ms` plus one tick). If skew
  exceeds the `16 ms` arrival window (or fan-in overflowed
  `MAX_TRACKED_ORIGINS`), $A$ releases its current state on that tick and
  converges when the slower push arrives.
- **XSPACE-64.** While non-rule-backed `DerivedExport` mirrors release when
  their last consumer parks (XSPACE-26), a parked space $R@S_1$ with an
  armed cross-space rule watching `source_space` $C@S_2$ (`RuleTrigger`,
  SERVER-62)—and any parked intermediate derived space $B@S_2$ in a
  `rule_backed` chain $C@S_3 \to B@S_2 \to R@S_1$—keeps a server-level
  `RuleWatch` registration in the consumer server's directory and on the
  upstream server while holding zero open-space memory for the parked
  spaces (SERVER-35). The peer directory timer renews `RuleWatch` entries
  without waking $R$ (SERVER-31). Each `RuleWatch` cursor tracks
  `(source_gen, acked_by_gen)` where `acked_by_gen` records for each recent
  source generation the watch has observed `(verified_through_batch,
  last_acked_pos, last_acked_ordinal)`. For an _occurrence rule_ (VIEW-64),
  the source space persists each matching trigger occurrence under its birth
  generation-scoped retry key `(source_space, origin_gen, source_pos,
  ordinal)` (preserving `origin_gen` across backups and restores, together
  with the file's `generation_lineage` chain of `(gen, fork_pos)` segments
  in `meta`, STORE-70, SERVER-46) and its before-and-after trigger labels
  (XSPACE-10, XSPACE-13, LABEL-82, VIEW-68); `RuleWake` notifies $S_1$,
  which wakes $R$, drains every retained occurrence along $C@S_2$'s active
  `generation_lineage` segments strictly after `acked_by_gen[origin_gen]` in
  `(VIEW-65, VIEW-66)` order, and updates `acked_by_gen[origin_gen]` as each
  firing commits. Across quiet batches in $C@S_2$ that produce zero matching
  occurrences after `(last_acked_pos, last_acked_ordinal)`, $S_2$ tracks the
  highest durable match-free batch `verified_through_batch` in the active
  generation and returns `(source_gen, verified_through_batch)` on each
  `RuleWatch` renewal (and before advancing `history_floor` while connected)
  so $S_1$'s directory advances `acked_by_gen[source_gen].verified_through_batch`
  without waking parked $R$. When $C@S_2$ restores a backup as `new_gen`
  (even across branching restores, such as restoring an earlier backup as
  `gen = 1` and later restoring a sibling `gen = 0` backup as `gen = 2`),
  $S_2$ reconciles `acked_by_gen` against `new_gen`'s `generation_lineage`
  segments (ignoring non-ancestor generations such as `gen = 1`), draining
  every retained occurrence in each ancestor segment strictly after
  `acked_by_gen[segment_gen]` alongside post-restore occurrences born in
  `new_gen`, and reporting a `restore-gap` / trim-overflow fault whenever
  ancestry cannot be established in `acked_by_gen` or `source.history_floor`
  exceeds the earliest unverified batch of an ancestor or active segment
  (whereas a _latest-state rule_ under VIEW-64 coalesces to one run against
  the caught-up state with joined trigger labels). On peer reconnect, $S_1$
  re-presents each `RuleWatch` cursor and $S_2$ immediately delivers any
  pending `RuleWake`. On revocation (XSPACE-49), $S_2$ cancels the watch and
  notifies $S_1$.
- **XSPACE-65.** When the kernel on server $S_1$ checks point space
  membership `(principal, Space(C))`
  ([LABEL-110](08-labels-and-policy.md#the-acting-principal-and-evidence))
  for a row stored in or passing through $S_1$ and space $C$ is hosted on
  another server $S_2$, $S_1$ evaluates against a per-principal
  role-membership lease signed by $S_2$ (XSPACE-21). $S_1$ requests the
  lease with `principal`'s viewer proof naming `(consumer_server = S_1,
  resource = RoleCheck(C), expiry)` (XSPACE-17), and $S_2$ returns a signed
  statement over `(C, generation, policy_pos, grant_pos, principal,
  reader_or_higher, valid_until)` (`reader` or higher satisfies a space
  clause under [SPACE-10](21-spaces-and-membership.md#members-and-roles))
  without exposing $C$'s full member list
  ([SPACE-16](21-spaces-and-membership.md#the-space-instance)). While the
  lease is current (XSPACE-21), $S_1$ memoizes the point fact in `O(1)` for
  display reads with no round trip (XSPACE-36); when no current lease is
  held, `LABEL-110` fails closed (LABEL-74) and initiates an asynchronous
  lease fetch that reactively reevaluates open subscriptions upon arrival
  (§18.4.5). Revoking `principal`'s role in $C$ sends a revocation message
  to $S_1$ (XSPACE-49) that drops the role lease, invalidates `LABEL-110`
  memo entries, and removes withheld rows on the next local frame tick
  after $S_1$ receives the revocation or reaches lease expiry (XSPACE-50,
  XSPACE-61). Any commit on $S_1$ whose admission depends on
  `(acting_principal, Space(C))` takes the freshness fence against `(C,
  generation, grant_pos)` on $S_2$ before committing (XSPACE-33,
  XSPACE-34).
- **XSPACE-66.** An event that needs an instance on another server, and
  finds no current copy of it, commits nothing and is set aside. The server
  asks for the copy without waiting for it, and gives up the space's turn
  and the event's write admission, so a slow peer delays no other session
  and no seal of the space (XSPACE-63). Later events of the same session in
  that space wait behind it and keep their order. When an answer arrives,
  the event is admitted again and runs from the start under the same event
  identifier. An event asks at most three times and waits at most five
  seconds in all. Past these bounds, or when the peer cannot be reached, the
  event is refused as unavailable with nothing recorded, and the client can
  send the same event again. Both bounds begin again after a wait for the log
  (STORE-94), because a copy can expire meanwhile. A session has at most eight
  events that wait in a space, and a space has at most sixty-four. The next one
  is answered `busy` (SERVER-21). A refusal by the
  other server reads as `NotFound` (XSPACE-56). A handler can store, pass,
  and compare a reference to the instance. It is refused as unavailable,
  again with nothing recorded, when it reads a value of the instance,
  because a commit that depends on that value needs the fence of XSPACE-33.
  A view does not wait. It shows the value as `syncing` and is updated when
  the copy arrives.

### Writes across spaces

- **XSPACE-9.** A write into another space is an event in that space's
  queue, under the acting principal and with the integrity the write
  carries. It passes that space's admission and commit checks. Nothing
  writes to a space's store by any other path.
- **XSPACE-10.** The commit that causes a cross-space event writes a row for
  it in the same transaction. Delivery uses a retry key made from the source
  space, the source generation (STORE-70), the source position, and an
  ordinal, so a redelivery within the same generation returns the recorded
  outcome while a space restored to a higher generation delivers a fresh
  action. A call that already waits when its space is restored keeps the
  generation it was recorded in, so it is still the same action. The source
  records the outcome when it arrives.
- **XSPACE-11.** A rule for who may write is implemented once, in the
  kernel, and every path calls it. What an empty list of writers means is
  stated by the specification and not by a caller.
- **XSPACE-67.** A handler or a control calls a verb of an instance in
  another space as it calls one in its own space. The view holds a
  reference to the instance and an interface that names the verb. The same
  event can make several calls, change the person's session state, write
  rows and request effects.
  1. The event passes the checks of the calling space. A reader can use
     a control unless it requires the owner. Each write needs the role for
     its scope or the role declared by its handler (SHARE-22). One commit
     records the writes and a row per call, numbered in handler order. A
     refusal here leaves no calls. A refusal in a called space leaves that
     commit intact. The client sees the press as admitted (CALL-18).
  2. The called space finds the verb through the caller's interface, as a
     reference in one space does, and checks the acting person's current role
     and access. The person who made the pattern gives the call no authority.
     The call counts against the rate of SERVER-24 there. One over it waits for
     the next second, and is refused as `budget` if that has no room either. A
     call whose verb reads a third space waits while that space is in use.
  3. Each answer and the removal of its call commit together. The calling
     space answers the waiting sessions with the last such commit. A refusal
     leaves the draft in the tab. When all direct calls commit, the tab applies
     the edits that the person has not since replaced, also those that called
     verbs made in other instances of its space (CLIENT-54). A field of a row that
     belongs to the connection survives closing the view. Pending values count
     toward the connection's limit. An undisclosed answer
     withholds the outcome. Otherwise the first refusal in handler order
     decides it. Receipts stay for two days to allow for clock differences.
  4. Evidence of a reviewed press belongs only to its own verb. A commit of
     local writes or several calls consumes it. When one call is the sole
     change, the caller reserves the evidence until that call settles. A
     commit consumes it (LABEL-77). A refusal or fault releases it unless
     the outcome leaves open whether the called verb ran.
  5. A called verb can make further calls. Its own commit answers its caller
     and records those calls together. Each step counts toward VIEW-70.

  One person's calls from one space to another run in the order they were
  made. They do not wait for the calls of another person or to another space,
  except while a space that failed is opened again.
- **XSPACE-68.** Labels go with a call, and the rules of one space apply to
  them in the other.
  1. Data of the calling space goes with its label. Data that has none gets the
     label of its space (SPACE-10). The label of a session's own input is the
     one that its event gives it. The event of a page holds values without
     their origin, so the server reads the origin from the verified plan. A
     value that a control, or a field of the session, can take from stored data
     has the label of the calling space. So has one that it can take from
     another instance than the called one, because which instance a view names
     is data of its space. A form that the server does not model counts as
     stored data. An event names its handler and not the control that sent it,
     so the plan's answer covers all controls that send to the handler. A
     constant has no label, also if stored data decides which control the page
     shows. A constant that a handler stores in the session can have one,
     because it tells what decided that the handler stores it. Where this also
     decided whether the handler made a call, the call has already shown it to
     the called instance. So neither which instance that is nor what it exports
     adds a label then. A session can keep what it copied from an instance
     after the view names another one. So such a copy counts as stored data if
     a handler of the view, or an instance around it, can change which instance
     that is.
     A verb that a handler called can have written a field of the session
     (CLIENT-54). The caller can have sent stored data. So every field and list
     that a called verb wrote counts as stored data for as long as the tab
     lasts, and so does each field that a handler can fill from it. This also
     holds for what a called verb of the same space reads in the tab before it
     calls another space. The browser
     states these fields with an event whose handler calls another instance.
     The server knows them only for as long as the session lasts. That a
     pattern exports a verb which writes a field adds nothing.

     The label that a stored value or an export declares does not reach the
     event of a page that shows it. That is so for every event of a page, and
     also inside one space. Nor does the event of a page say which instance a
     value came from if the view has named another one since the page showed
     it, or if somebody has replaced it with `bind`. The runtime does not support
     this yet.
  2. The field that receives a value decides whether it admits the label, as
     for any other write. A field without declared confidentiality admits
     public data. Data of a space that everyone can read is public.
  3. What the calling handler read before it made the call labels the call,
     and so labels everything that the called handler writes.
  4. A value that the called instance exports has the label of the called
     space while the view holds it. It returns without that label, because the
     called space gives it the same one. A label that the export declares
     stays.
  5. The reference that names the called instance adds no label. Whether
     another reference is set, and which instance it names, is data of the
     calling space.

  No other clause is removed because a call crosses. That takes a declared
  release, as within one space. Integrity crosses too (LABEL-7).
- **XSPACE-69.** The called space learns who acted, with which session key,
  when, which verb, and the argument. Its retry key is a digest that includes
  a random value, so it does not name the calling space or its position. The
  caller learns whether the call committed, or the class of the refusal. The
  called space's refusal text stays there. The label of the result goes to the
  calling space only if the called space shows the person the result. The
  called space keeps its retry record for two days. It
  looks for that record before it looks for the verb, so a call that committed
  is reported as committed after its instance was upgraded or removed. A call
  without a receipt that arrives past the retry window (STORE-17), or after
  the called space was deleted, is
  refused as `expired`. The class then says that the outcome is not known,
  because an earlier delivery can have run.
- **XSPACE-70.** The called space checks a delegated or narrowed session as it
  checks one that calls the verb directly: which spaces, role and verbs its
  grant covers. The server stores these limits with the call, and no key and no
  signature. If the session ends, the server restarts, or the calling space is
  opened again after a failure, before the call runs, the call runs with the
  same limits. It is refused with class `session` and the case `ended` if an
  `acts-for` link of the session has expired or was revoked by then (IDENT-20).
  A session that could also read as another person cannot do so once it has
  ended. The person's own access is checked then. A call whose limits the server
  cannot read is refused as `unavailable`.
  What the call changed can make an event of a rule due, in the
  called space or in another one. An event that runs as the creator of its
  instance does not depend on that session (VIEW-90). An event that has the
  principal of the person, as that of an `agent` call has, has the limits of the
  same session, also after that session has ended, until an `acts-for` link of
  it has expired or was revoked (IDENT-20). The server can load the
  exports of another instance for such an event even after the person's tab
  closes (VIEW-90). A session that has all of the person's
  access adds no limit to a call. The call then depends on the person's access
  when it runs, and not on that session or its key.

  A rule calls as the person it runs for (VIEW-90). A rule, a response and
  a merge record their own outcomes with the calls they make. A branch sends
  nothing until its events replay at merge. The limits for the replay are
  those of VIEW-90. Opening either space continues a waiting call, including
  when the called space opens as a Home.

  An argument can contain instance references and numeric vectors, including
  inside records and arrays. XSPACE-68 applies to each value. The call records
  the space and identity of each referenced instance. In that space it has its
  local handle again. Elsewhere the receiving space binds the address to its
  handle when it commits. Passing a reference gives no access to the target.
  Reading through it uses the acting session's access (CFC §8.2.1).
  A numeric vector keeps its component bits.

  The runtime does not support a call from an event with a paired edit, an
  argument that holds another kind of reference, a file, an opaque value, a
  model vector or reviewed text, a verb that needs a reviewed gesture, and a
  space that this server does not hold. As after a direct call, a called
  verb can call other instances of its space, read the
  exports of other instances, create instances, and store a pattern with
  arguments. A call to another instance of its space keeps the label of the
  argument and of what decided the call. For example, data that the calling
  space has stored has the readers of that space.
  A call waits without an outcome while the called space cannot run it, or if
  that space leaves this server after the call is recorded. A call to an
  instance whose plan the core cannot run does not wait (LIFE-98).

### Two commits

A rule in one space that fires on a commit in another is two durable
commits, and they run one after the other.

1. Space A commits its batch at position _p_, with the row of XSPACE-10
   for the event it causes, and syncs.
2. When A's sync returns, the event is put on space B's queue in the same
   turn of the server. No tick and no timer sits between the two.
3. Space B runs the event in its next batch and syncs.

- **XSPACE-12.** Nothing from a batch is released, to a session, a sink,
  another space, or another server, before the batch is durable.
- **XSPACE-13.** A crash between the two commits leaves A's row for the
  event with no recorded outcome. When A is opened it delivers the event
  again under the same retry key, and B runs it once (XSPACE-10). A delivery
  that stopped because B could not be opened starts again when B is opened.
- **XSPACE-14.** No batch reads state of another space that is not
  durable, and no batch depends on a batch that is not durable. Recovery
  therefore never discards a durable batch, and a space is recovered from
  its own file alone.
- **XSPACE-15.** The two commits are not overlapped. The target for a rule
  across two spaces is the sum of two durable events with nothing between
  them ([Targets and measurement](01-targets-and-measurement.md)), and the
  sequential path meets it without a reader of state that is not durable.

### Messages between servers

- **XSPACE-16.** Two servers authenticate each other with their server keys
  on a persistent connection.
- **XSPACE-17.** A request made for a viewer carries proof that the viewer
  asked: a statement signed by the viewer's key that names the consumer
  server, the export (or `RoleCheck(space)` for a standalone membership
  lease of XSPACE-65), and an expiry. The source evaluates with the
  principal that proof establishes, and never with a viewer the consumer
  server merely names.
- **XSPACE-18.** The `abi` crate specifies the encoding of a viewer's
  reads. A link for following has two requests. One reads the releases of a
  source and lineage. The other asks for material by hash
  ([FOLLOW-41](25-releases-and-following.md#across-spaces-and-servers)).
  Each has one response. A reported size is the encoded length.
- **XSPACE-19.** A message names the source space's generation
  ([SERVER-46](11-server-host.md#configuration-deployment-and-backup)). A
  receiver discards a message for a generation it no longer holds.

`cf-peer/1` is the encoding of a viewer's reads. The
[`abi` crate](../../../runtime/core/abi/README.md#peer-reads) specifies its
messages. A consumer server opens a stream for one viewer in one space, and
watches exports there. The source evaluates them, pushes each change and
revocation, and confirms on request that the watches are current. The messages
carry no lease, event or commit, and the source reads for the viewer as at most
a reader.

A stream forwards the evidence of the session its viewer opened. The source
verifies the viewer's signature itself, so a consumer server cannot name a
viewer who never opened a session. The evidence does not meet XSPACE-17: it
names no consumer server and no export, and it has no expiry of its own, so
the evidence of a session on the viewer's own key never ends. A
source therefore accepts it only from servers of its own deployment. The
statement that XSPACE-17 describes has a place in the messages, and a source
refuses it until the last ruling [below](#rulings-needed) is made.

A consumer server keeps the images it watches in memory, as a mirror does. A
confirmation takes the place of a signed lease. An image is shown for at most
15 seconds after the consumer sent the renewal that the source confirmed, and
the consumer renews every 5 seconds. Counting from the request needs no
agreement between the two clocks, and a slow answer only shortens the time. All
images on one stream take the cut of its latest confirmation. A lapsed or
refused image is removed, and the views that used it are computed again. Only
display uses an image. No commit depends on one, so these reads need no fence.

A view follows a space that moves. When a server gives up a space or opens one,
it computes the views that read the space again, through an image or in place.
While the space is closed for a move, those views keep what they show. A view
that wishes for its viewer's home keeps its value while the home is on another
server, because a wish reads the home only in place.

### Mirrors and leases

A _mirror_ is a copy, on the reading server, of a projection that a remote
space exports to a grant holder. A _lease_ is the source's signed statement
that the mirror is current until a stated time.

```rust
struct OriginCursor {
    space: SpaceId,
    generation: u64,
    position: u64,
}

struct Lease {
    mirror: MirrorId,
    space: SpaceId,
    generation: u64,
    export: ExportId,        // the exported view, by identifier
    params_digest: [u8; 32], // the bound parameters
    viewer_class: Vec<u8>,   // canonical record of who the rows are for
    position: u64,           // the source position the mirror reflects
    max_upstream_hops: u8,   // 0..=16 (XSPACE-62)
    origins_complete: bool,  // false only when fan-in > 64 roots (XSPACE-63)
    upstream_origins: Vec<OriginCursor>, // at most 64 tracked causal roots
    valid_until: u64,        // seconds
    signature: Signature,    // by the source server's key
}
```

- **XSPACE-20.** The source derives a lease's export, its ceiling, and its
  lifetime from the grant. It checks the requester against the grant's
  grantee and the requested export against the grant's resource. It sends no
  row the grant does not cover.
- **XSPACE-21.** A lease is signed with a key its holder cannot derive. The
  mirror verifies the signature when a lease is installed and at each
  extension. A read is served only while the reading server's clock, plus
  a stated allowance for skew, is before the stored expiry. A reading
  server whose clock trails the source's by the whole allowance therefore
  stops at or before the expiry on the source's clock, and never after
  it.
- **XSPACE-22.** The source maintains the exported projection as a view
  whose consumer is the mirror, and pushes each committed change with its
  rows and their labels. Applying a change needs no call back to the source.
- **XSPACE-23.** Each pushed change names the position it starts from and
  the position it reaches. A mirror that sees a gap asks for the projection
  again.
- **XSPACE-24.** Each push or heartbeat extends the lease. A read against a
  current lease is local and makes no round trip.
- **XSPACE-25.** When a lease lapses, the mirror's rows are removed from
  memory, and reads of it are unavailable until it is established again.
- **XSPACE-26.** A mirror exists while it has a consumer. When the last
  subscriber leaves, the reading server releases the lease and the source
  stops maintaining the projection.
- **XSPACE-27.** A view over a mirror is an ordinary view. The mirror is one
  of the view's inputs, and a pushed change is considered for invalidation
  like a local write
  ([Queries, views, and rules](07-queries-views-and-rules.md)).
- **XSPACE-28.** A mirror may also be kept between two spaces on one
  server. The starting point on one server is direct snapshot reads, and a
  mirror is added only where measurement requires it.

### Remote stages

A _remote stage_ is the part of a query that a remote server evaluates.

- **XSPACE-29.** A query has at most one remote stage. The reading server
  sends each remote server one request covering all of that server's spaces,
  every request leaves together, and the reader joins the results.
- **XSPACE-30.** A hop whose target is known only from another remote
  server's result would need a second round trip. The plan is accepted only
  if the reader already holds the reference columns for that hop in a
  mirror.
- **XSPACE-31.** The number of sequential round trips between servers that a
  query can take is computed from its plan and stated in its interface
  ([Compiler and plan](03-compiler-and-plan.md)).
- **XSPACE-32.** A request names an installed sub-plan by handle, and
  carries its parameters, the fields requested, the viewer's proof, and the
  position the reader last saw. When nothing changed since that position the
  response says so and carries no rows.

### The freshness fence

A _freshness fence_ is for a commit whose admission depends on remote state
being current, such as a grant not having been revoked.

- **XSPACE-33.** Before it commits, the sequencer sends each remote
  authority the positions it relied on, all together. Each authority answers
  with a signed confirmation that nothing relied on has changed up to a
  position it names, valid for a short stated time.
- **XSPACE-34.** The commit records its basis: each remote space, its
  generation, and the confirmed position. The commit is made only while
  every confirmation is valid. Otherwise the fence is taken again.
- **XSPACE-35.** A commit that spends authority held in another space sends
  that space a consuming event and commits only on its durable outcome. If
  the local commit then fails, the authority stays spent.
- **XSPACE-36.** A read for display takes no fence.

### Contracts at binding

An exported view has a _contract_: its fields by permanent identifier, with
their types and whether each may be empty; what identifies a row; its
parameters and their types; its row mode; and the labels its fields may
carry. A row has the identity of the stored row that it comes from, or a key
that an operator computes. An upgrade keeps which of the two it is, and for
a key also the operator, its site and the type of the key. How the key is
computed and the order of the rows are not part of the contract. The label
of each column is. Where it names the stored fields that the column is read
from, a list that reads other fields does not fit. An element of a computed
list is a value. A consumer that keeps one keeps a copy. At the
same site a group or distinct value keeps its identity if its key stays the
same, even if the calculation changes (DATA-41). A new key gives a new
element. A union can also give a row a new identity for each occurrence
after the first ([VIEW-87](07-queries-views-and-rules.md)).

- **XSPACE-37.** A binding is checked against the contract when it is made
  and when either plan is upgraded. An export that does not satisfy what the
  consumer's plan expects fails the binding. The order of an exported list
  is not part of the contract. An upgrade may change it, and a consumer that
  needs an order sorts the rows itself. If a provider passes on the
  exports of an input ([LANG-61](02-pattern-language.md)) that leads out of
  the space, or that the check cannot follow for another reason, an upgrade
  is checked against what the provider declares for that input. A verb whose
  arguments fit at an upgrade by their numbers alone, and not by name
  (XSPACE-38), does not stop the upgrade. The binding stays, and a call of that
  verb has the outcome `plan-changed` until one of the two plans has the names
  of the other. A call has the same outcome wherever its verb no longer takes
  its arguments or returns what the caller expects. A caller without the role
  for the verb gets the same refusal as before the upgrade. The save, and a
  check of it, have a notice for each binding of an input in the same space,
  which names both patterns and the verb. There is no notice for a caller in
  another space, for a reference in a row, or for a save on a branch. A
  reference that a row or an event holds is no binding. Neither an upgrade nor
  the event checks its interface. A field that the plan asks for and that such
  an instance does not give is unavailable where the plan reads it (VIEW-79),
  also if the plan calls the field optional and the instance has it with another
  type. The type of a field that is itself a reference to an instance includes
  that instance's interface. The other fields of the instance and its view are
  not affected.
  A binding stays stored after one of its two instances is removed, because a
  branch from before the removal still shows that instance. An upgrade does
  not check the binding of a removed consumer. If the provider is removed,
  the consumer can drop the input. An input it keeps must keep its kind.
  Reinstalling an accepted release after a restore skips this upgrade check
  ([FOLLOW-46](25-releases-and-following.md)).
- **XSPACE-38.** When a binding is made, fields are matched by exported
  name and type as [DATA-34](05-data-model.md) says, and the binding stores
  the match. After that a field is matched by its identifier. It is never
  taken by its position, and a missing field is never filled from another
  one. A record inside a value has names and no identifiers, so its fields
  are matched by name at each of these checks and at each read. Where one
  of the two plans states no field names, such a record matches only a
  record with the same field types in the same positions. That check does
  not tell a tuple from a record: a plan whose only records are tuples
  states no field names.

  The arguments of a verb are matched by name at each call as well. A plan
  states the names for each verb that it exports and for each verb of an
  interface that it requires or provides. An optional argument that the caller
  does not name arrives without a value. A plan without these names comes from
  an earlier compiler. Its arguments are matched by their numbers, which follow
  the order of the names in that plan.
- **XSPACE-39.** A consumer's plan handles all three results of "What a
  source can answer". The compiler rejects a plan that reads a foreign input
  as rows without saying what a refusal and an unavailable source show.

### Labels across a boundary

Label identifiers are local to a space
([LABEL-7](08-labels-and-policy.md#representation)).

- **XSPACE-40.** No label identifier crosses a space or a server. A message
  carries a dictionary of canonical label records, and each row refers to
  entries of that dictionary. The receiver interns the records and stamps
  its own identifiers before any check runs.
- **XSPACE-41.** The dictionary covers every place a label occurs in a row:
  the header's components, each field's own label, and the labels carried
  inside a reference value. A record the receiver may not learn is redacted
  as the specification's rule on label metadata requires (§4.6.4).
- **XSPACE-43.** Confidentiality and integrity are checked separately. No
  value of one skips the check of the other.
- **XSPACE-44.** A cached translation between two dictionaries is keyed by
  the source space and its generation, and is dropped when the source is
  replaced, restored, or closed.

### Pushdown

- **XSPACE-45.** A bound input may be a query that takes parameters
  ([Data model](05-data-model.md)). The parameters and the list of fields
  the consumer reads are sent to the source, and the source evaluates the
  query with its own indexes.
- **XSPACE-46.** A join runs on the side that owns the rows it reads, where
  the plan allows.
- **XSPACE-47.** For a fixed number of matching rows, the rows the source
  reads, the records that cross, and the bytes sent do not grow with the
  size of the source.
- **XSPACE-48.** When the source has no index for a bound query's predicate,
  the binding reports a cost diagnostic when it is made. The read is not
  served by a scan without that report.

### Revocation

| Where the reader is | When a revocation takes effect |
| --- | --- |
| The same space | The next check |
| Another space on the same server | The next read, by XSPACE-5 |
| A mirror | When the reading server acknowledges the revocation message, or when the lease expires, whichever is first |
| A fenced commit | A commit whose confirmed position precedes the revocation is admitted. One that would be confirmed after it is refused. |

- **XSPACE-49.** On a revocation the source sends each affected mirror a
  revocation message. The reading server removes the mirror's rows,
  discards any change that arrives for it afterward, and acknowledges.
- **XSPACE-50.** The lease length bounds how long a reader whose access was
  revoked can still be shown mirrored rows when the message does not
  arrive.
- **XSPACE-51.** A view derived from a revoked source is computed again with
  that source unavailable. A row that a handler or a rule already wrote from
  mirrored data stays, under the label it was written with, which includes
  the source's label. Whether a reader may still see it is the ordinary
  check of that label against current grants.
- **XSPACE-52.** Each interleaving of a revocation with a read, with a
  pushed change, and with a dependent commit has a test over a transport
  with real delay.

### How claims about servers are tested

- **XSPACE-53.** A figure or a claim about two servers comes from two
  processes with a socket between them and the stated delay on that socket
  ([TGT-4](01-targets-and-measurement.md)).
- **XSPACE-54.** A figure about work done in parallel comes from executors
  that run at the same time.
- **XSPACE-55.** A test of access across spaces uses principals that are
  authenticated separately.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A refused foreign read reaches the consumer as success with zero rows | XSPACE-1, XSPACE-2 | T-XSPACE-1 | B-096 |
| A missing source reads as an empty relation | XSPACE-1, XSPACE-39 | T-XSPACE-1 | B-097 |
| A foreign row's field is taken by position when its name is missing | XSPACE-37, XSPACE-38 | T-XSPACE-2 | B-098 |
| A join across a boundary cannot tell an absent match from a present empty one | XSPACE-37, and the left join rule of module 07 | T-XSPACE-2 | B-099 |
| Per-field integrity and provenance are rebuilt from the row label on import | LABEL-7 | T-XSPACE-3 | B-100, C-149 |
| A foreign query transfers and scans the whole source for two matches | XSPACE-45 to XSPACE-48 | T-XSPACE-4 | B-101 |
| A replaced space's label translations stay cached, and a reused identifier takes the old meaning | XSPACE-44, XSPACE-19 | T-XSPACE-5 | B-102 |
| A public result skips the integrity check at a boundary | XSPACE-43 | T-XSPACE-5 | B-103 |
| A foreign label identifier is looked up in the local dictionary | XSPACE-40 | T-XSPACE-5 | B-104, C-154, A-017 |
| Redaction leaves labels embedded inside reference values | XSPACE-41 | T-XSPACE-5 | B-105 |
| A cross-space message writes to the target's store without its checks | XSPACE-9 | T-XSPACE-6 | B-106 |
| Two paths implement one authorization rule and disagree | XSPACE-11 | T-XSPACE-6 | B-107 |
| A freshness check is documented as a minimum and implemented as exact | XSPACE-33, XSPACE-34 | T-XSPACE-9 | B-108 |
| A cross-space notice exists only in memory and nothing delivers it | XSPACE-10 | T-XSPACE-6 | C-143 |
| A rule runs against another space's batch before that batch is durable. A reader sees its result, the next batch builds on it, and a discard has to revert grants, derived rows, and queued effects | XSPACE-12, XSPACE-14 | T-XSPACE-13 | D-021 |
| One space keeps a result that names a position of another, and after a crash other work is committed at that position | XSPACE-14 | T-XSPACE-13 | D-002 |
| A skip-policy check reads the wrong relation's policy | XSPACE-3 | T-XSPACE-1 | A-003 |
| Servers in a measurement are objects in one process, and the delay is a constant added to a figure | XSPACE-53 | T-XSPACE-12 | C-144, A-262 to A-265, B-109 |
| Work reported as parallel runs serially | XSPACE-54, XSPACE-8 | T-XSPACE-12 | C-145, A-260 |
| Rows, closures, and dictionaries pass between servers by reference, and sizes are estimates | XSPACE-7, XSPACE-18 | T-XSPACE-11 | C-146 |
| A lease's authenticator can be computed from public fields and is never verified | XSPACE-21 | T-XSPACE-7 | C-147 |
| The source evaluates with a viewer the consumer merely names | XSPACE-16, XSPACE-17 | T-XSPACE-7 | C-148 |
| A lease ignores the grant's grantee and resource and takes its ceiling from the requester | XSPACE-20 | T-XSPACE-7 | C-149 |
| An expired lease leaves its rows in memory, and a revocation that does not arrive is honored only after an hour | XSPACE-25, XSPACE-49, XSPACE-50 | T-XSPACE-8 | C-150 |
| A fenced commit commits after the grant it checked was revoked | XSPACE-33 to XSPACE-35 | T-XSPACE-9 | C-151 |
| Join targets and changes after a cursor leave a server unchecked | XSPACE-6 | T-XSPACE-10 | C-152 |
| A shipped query is a hand-built descriptor run by a separate evaluator, and no view is maintained from a mirror | XSPACE-7, XSPACE-27 | T-XSPACE-10 | C-153 |
| A cascade across spaces is bounded only by a count its caller supplies | [SERVER-27](11-server-host.md#the-sequencers-queue) | T-XSPACE-6 | C-139, A-150 |
| A multi-hop diamond across spaces emits an intermediate glitch frame, deadlocks or loops on a reference cycle, or loses a dynamic retarget or upstream revocation at hop 2 | XSPACE-57 to XSPACE-59, XSPACE-61 | T-XSPACE-16 | |
| Catching up a woken multi-hop chain scans unchanged upstream relations, uses stale label translations after a restore, or wakes sibling parked spaces that no viewer opened | XSPACE-60, SERVER-62 | T-XSPACE-17 | |
| A cross-server chain loops on a multi-server cycle, exceeds 16 hops across shared mirrors, stalls indefinitely on one slow diamond leg, drops a rule wake while the consumer space is parked or a peer socket reconnects, or leaks a remote space's roster or serves stale unleased membership for `Space(C)` | XSPACE-62 to XSPACE-65 | T-XSPACE-18 | |
| An event that waits for a slow peer holds the space's turn or its write admission, runs out of order within its session, commits twice, or commits a value read from an unfenced copy | XSPACE-66 | T-XSPACE-19 | |

## Tests

- **T-XSPACE-1. Three results.** A source that holds no rows, a source that
  refuses, a binding that is missing, and a lapsed lease give the consumer
  four results it can tell apart, of which the last two are both
  unavailable. A consumer that asks whether a required approval exists never
  reads "no" from a refusal. The same holds through a companion on the same
  server and on another server.
- **T-XSPACE-2. Contract.** An export whose fields are reordered binds and
  reads correctly. An export that lacks a field, or changes a field's type,
  or changes what identifies a row, fails the binding. Replacing a field
  of an exported record with another of the same type and position fails
  it too, and a save that would do so is refused with the name of a consumer
  bound in the provider's space. An upgrade that changes the order of a view
  is installed, and an open page of a consumer then shows each row once, in
  the new order. A foreign left join distinguishes no match from a match
  whose field is empty.
- **T-XSPACE-3. Field labels.** A row with one field written by one author
  with verified integrity and another field written by a second author
  without it is read through a companion. The first field is shown and the
  second is withheld, exactly as in a direct read.
- **T-XSPACE-4. Pushdown.** With two matching rows held fixed, a bound query
  is run against a source of 100 and of 10,000 rows. Rows read at the
  source, records crossing, and bytes on the wire are the same at both
  sizes. The consumer's plan is unchanged between two layouts of the
  provider.
- **T-XSPACE-5. Labels.** Two spaces whose dictionaries assign different
  identifiers to the same label, and the same identifier to different
  labels, exchange rows, and every decision equals the decision made from
  the canonical records. A space is replaced and its old translations are
  not used. A public row that lacks a required integrity is refused. A
  reference value nested in a row crosses with its labels translated.
- **T-XSPACE-6. One commit path.** A cross-space event is refused when the same
  write sent by a session in the target space would be refused. After a
  kill between the source's commit and delivery, the event is delivered
  once and has one outcome. The same holds for a call that a person's button
  makes, and for a failure in either space at each step. Data stored
  beside the view crosses with its label, and a field that does not admit the
  label refuses the call. A cycle of rules between two spaces stops at the hop
  bound with an outcome.
- **T-XSPACE-7. Leases.** A lease request by a server for a principal other
  than the grant's grantee, for an export the grant does not name, and with
  a ceiling wider than the grant's, are each refused, and the reading server
  receives no row. A lease whose signature or expiry was altered is not
  used. A request with no viewer proof is refused. With the reading
  server's clock behind the source's by the whole skew allowance, a read
  made when the source's clock reaches the expiry is unavailable.
- **T-XSPACE-8. Revocation.** Over a socket with 25 ms of delay each way: a
  read during the delay, a pushed change that arrives after the revocation,
  and a revocation message that is dropped. In each case the reader is shown
  nothing after the acknowledgment or the expiry, and the mirror's rows are
  gone from memory, by measurement. A view over the mirror is computed again
  as unavailable.
- **T-XSPACE-9. Fence.** A fenced commit is started, the grant is revoked at
  the authority before the confirmation, and the commit is refused. A
  revocation after the confirmed position leaves a commit whose recorded
  basis precedes it. A confirmation that has expired is not used. A spent
  authority cannot be spent twice by two servers racing.
- **T-XSPACE-10. Every path checked.** With no grant, a join to a row the
  viewer may not read returns nothing from the source. The same request with
  an old cursor returns nothing more than the full request does.
- **T-XSPACE-11. Encodings.** Every message between servers is encoded and
  decoded, and its reported size equals its encoded length.
- **T-XSPACE-12. Two processes.** The across-servers targets are measured
  with two server processes, a delay proxy between them, and concurrent
  executors, and the record says so.
- **T-XSPACE-13. Two commits.** B's batch is never durable before A's. A
  kill before A's sync leaves neither commit. A kill after A's sync and
  before B's leaves A's, and after recovery B runs the event once. A commit
  that replaces work A lost in a crash never leaves B holding a result of
  the lost work. The time between A's sync and the start of B's batch
  holds no tick.
- **T-XSPACE-14. Mirror equals direct read.** At each position, a read
  through a mirror equals a direct read of the source at that position for
  the same viewer.
- **T-XSPACE-15. A stored reference into another space.** A list holds
  ten rooms, each a reference to the root of a different space, and
  shows each room's title to a viewer with a role in all ten. The
  viewer's role in one space is revoked, a second space is deleted, a
  third row is seeded with a reference to a space that was never made,
  and a fourth space is on a server that is stopped. The first three
  rows read as `refused` in equal bytes, the fourth reads as `syncing`,
  and the other six still show their titles. A count of the rooms whose
  title is not empty is refused under a strict read. A handler that
  reads the revoked room's title is not run, and a handler that stores
  its reference in a second list runs. Two viewers with different roles
  in one room each read it as themselves through the one stored row.
- **T-XSPACE-16. Multi-hop diamonds, bounds, retargeting, and revocation.**
  Spaces $C$, $B_1$, $B_2$, and $A$ form a diamond where $B_1$ and $B_2$
  derive exports from $C$ and $A$ joins both. A commit in $C$ that changes
  its export evaluates $A$ once and delivers one glitch-free frame to $A$'s
  subscriber; a commit in $C$ to an unrelated relation advances no
  `export_rev` and runs neither $B_1$, $B_2$, nor $A$. Updating a dynamic
  wish or stored reference to form a cycle $A \to C$ or a 17-hop chain marks
  that input `Unavailable` with reason `Error` without hanging, and
  retargeting it to valid space $D$ restores a value with $D$'s labels.
  Tightening a row's label, revoking the viewer's role, or revoking a grant
  or delegation in $C$ while $B_1$'s and $B_2$'s exported data values and
  member lists stay unchanged propagates through $B_1$ and $B_2$ to $A$,
  removing withheld rows from the affected viewer's open subscription in
  one wave while leaving an unaffected viewer class untouched, and the same
  grant-only invalidation holds when $B_1$, $B_2$, and $A$ are parked, $C$
  revokes the grant with zero row writes, and $A$ is reopened.
- **T-XSPACE-17. Parked multi-hop catch-up.** Spaces $C \to B \to A$ are
  populated with 10,000 rows in $C$, materialized with stored
  `interface_relation` projections and `upstream_watermarks` in both $B$ and
  $A$, and parked alongside 500 other parked spaces derived from $C$. While
  $B$, $A$, and the 500 siblings stay parked, $C$ commits 10,000 unrelated
  writes, 999 user-partition batches, and 50 writes across 50 distinct keys
  in $B$'s bound key range that update 50 projected rows in $B$ and 50
  projected rows in $A$: zero of the 502 parked spaces open. Reading $A$
  first via `subscribe` with `once` propagates $B$'s `TransientExportDelta`
  into $A$, returns all 50 updated projected rows across both stored
  projections (not $A$'s stale stored projection; and when $B$ also durably
  updated `x = 1` and trimmed its `history_floor` past $A$'s `source_batch`
  while $A$ slept before $C$ changed `y = 1`, $A$'s `once` read takes step
  3's STORE-67 refresh from $B$'s complete wave state and returns `x = 1,
  y = 1`), and leaves the database files, watermarks, and writer epochs of
  $C$, $B$, and $A$ completely unchanged with zero writes and zero syncs
  (whereas a `once` `skip` read on $A$ that drops a withheld contributor
  under VIEW-10 and LABEL-84 promotes only $A$ to record its durable audit
  event while leaving $C$ and $B$ at zero writes and zero syncs). Opening
  $A$ next with a maintained `subscribe` opens $C$ and $B$ in parallel
  (`syncs` equals 0 on $C$), $B$ reads `change_index` entries proportional
  to 50 and both $B$ and $A$ promote once (`syncs` equals 1 each) to commit
  their 50 updated `interface_relation` rows and 1 `upstream_watermarks` row
  (51 rows each), and a second park and wake with no new space-partition
  writes and no elapsed `next_clock_ms` reads zero rows from $C$ even after
  further user-only batches push `history_floor` past `source_batch`. Letting a row expiry pass alongside
  one unrelated write in $C$ combines the `expiry` and `change_index` seeks
  on wake, and crossing a midnight date-bucket boundary refreshes the export
  without writing $C$. After $C$'s `history_floor` trims past an unabsorbed
  space-partition write or $C$ is restored with a higher generation, waking
  $A$ drops $B$'s cached label translations for $C$ and refreshes from $C$'s
  current index to the exact recomputed result.
- **T-XSPACE-18. Multi-server chains, diamonds, parked rule watches, and
  remote space membership.** Across four separate server processes connected
  through the delay proxy:
  1. A 3-server derived chain $C@S_3 \to B@S_2 \to A@S_1$ propagates an
     export commit from $C$ through leased mirrors to $A$, propagates a
     `TopologyUpdate` on a same-value retarget with a second consumer
     attached, removes a departing consumer's spine on `PathRelease`, and
     refuses a retarget cycle $C \to A@S_1$ or a 17th hop across shared
     mirrors as `Unavailable(Error)` without spinning traffic.
  2. In a 4-server diamond $C@S_1 \to \{B_1@S_2, B_2@S_3\} \to A@S_4$, when
     $B_2$'s delta arrives at $S_4$ within 5 ms of $B_1$'s arrival at $S_4$
     (tested across both periodic tick phases), $S_4$ coalesces both into
     one frame, whereas holding $B_2$ so it arrives more than `16 ms` after
     $B_1$ at $S_4$ marks $A$'s delta eligible at the `16 ms` window expiry
     for the next periodic tick (within `16 ms` plus one tick of $B_1$'s
     arrival) and converges once $B_2$ arrives.
  3. Both direct ($C@S_2 \to R@S_1$) and indirect ($C@S_3 \to B@S_2 \to
     R@S_1$) occurrence-rule chains park to zero open-space memory with
     `background_catchup = measure-only`, renew `RuleWatch` via the peer
     directory timer without waking $R$, preserve all firings and trigger
     labels across a `0 -> 1 -> 0` multi-commit disconnect, across a
     disconnect between two firings of one batch, and after $C$ is backed
     up at $p$ and at $p + 4$ (with an undelivered occurrence at $p + 2$),
     restores $p$ as `gen = 1` where $R$ acknowledges a firing at $p + 5$,
     and then restores the `gen = 0` backup at $p + 4$ as `gen = 2`
     (delivering the retained `(origin_gen = 0, p + 2, 0)` occurrence once
     and post-restore `gen = 2` commits once), deduplicate duplicate
     `RuleWake` deliveries, advance `verified_through_batch` across 100 quiet
     match-free batches in $C@S_2$ via `RuleWatch` renewal without waking $R$
     so trimming `history_floor` across that quiet prefix reports zero
     overflow, and report trim overflow when a disconnected `history_floor`
     trim passes an unacknowledged batch containing a missed firing.
  4. A row stored in $A@S_1$ whose label carries `Space(C)` for $C@S_2$
     starts fail-closed, upgrades reactively when $S_2$ issues a
     per-principal `RoleCheck(C)` lease (with zero member-list rows sent to
     $S_1$), disappears on the next local frame tick after $S_1$ receives a
     revocation or reaches lease expiry, restores on regrant with no row
     write, and refuses a dependent commit on $S_1$ when `C`'s role is
     revoked ahead of the freshness fence.
- **T-XSPACE-19. An event that waits for another server.** With a peer
  whose answers the test controls:
  1. While the peer is silent, an event that names one of its instances
     holds up no other session's commit and no seal of the space, and a
     later event of the same session commits after it.
  2. When the copy arrives, the event commits once, and an open view that
     showed `syncing` shows the value.
  3. An event past its deadline, past its three requests, or for a peer
     that cannot be reached is refused as unavailable, and the same event
     identifier commits when it is sent again. An instance the viewer
     cannot read is refused as `NotFound`.
  4. A handler that reads a value of the instance is refused as unavailable
     and commits nothing, from a client call and from a browser action.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) emits exports with their
  contracts, sub-plans for remote stages, and each query's count of round
  trips.
- [Data model](05-data-model.md) defines references into other spaces and
  bindings.
- [Store and commit](06-store-and-commit.md) provides snapshot roots,
  sequenced and durable positions, and the batch record that names a
  dependency or a basis.
- [Queries, views, and rules](07-queries-views-and-rules.md) evaluates
  sub-plans and treats a mirror as an input.
- [Labels and policy](08-labels-and-policy.md) decides grants, delivery, and
  what a revocation means.
- [Releases and following](25-releases-and-following.md) reads a
  publication's `releases` view through a snapshot or a request to the
  source, and reads a release's material by its hash.
- [Server host](11-server-host.md) provides the connection, generations, and
  the queue cross-space events enter.

## Rulings needed

Every row is also in
[the tables of module 08](08-labels-and-policy.md#rulings-needed). The owner
has ruled on two: a cross-space subscription is checked as a flow to the
source when it is made, and a statement whose existence is confidential is
kept in its issuer's partition. The other four are parked until the
milestone on two servers and the work on changes of access.

| Item | Why it needs a ruling |
| --- | --- |
| A mirror held under a lease | What a read for display may rely on between a revocation and its acknowledgment or the lease's expiry, including a leased membership check for a remote space (XSPACE-65) |
| A cross-space subscription as a flow to the source | The source learns that the reader is interested, and when |
| Statements read across issuers and partitions | §8.5 and §8.17 do not cover a set formed that way |
| A fenced commit admitted as of a confirmed position | Whether a commit confirmed before a revocation and made durable after it is admitted |
| Rows already derived from a source that is later revoked | XSPACE-51 relies on the stored label and retracts nothing |
| A viewer's proof presented by a consumer server | Whether a statement signed by the viewer is sufficient evidence for the source to evaluate as that viewer, and which server the delegations behind it name, since a delegation counts only on the server it names ([IDENT-30](22-identity-and-delegation.md)) |

## Open questions

- **The length of a signed lease.** It bounds exposure after a revocation and
  sets the heartbeat rate. The consumer of `cf-peer/1` uses 15 seconds and 5
  seconds. No value is chosen for the lease of XSPACE-21.
- **The validity of a fence confirmation,** and the allowance for clock
  skew between servers.
- **Mirrors and restarts.** XSPACE-25 keeps mirrors in memory. Whether a
  mirror is worth storing, encrypted or not, on the reading server is not
  decided.
- **An unmirrored one-shot query across three servers** is rejected by
  XSPACE-30 when no mirror holds the intermediate reference columns (leased
  mirrors handle multi-server derived chains under XSPACE-62). Whether any
  existing pattern needs an unmirrored three-server one-shot query is a
  question for the census.
- **A bound on the spaces one query reads.** XSPACE-8 issues the reads of
  a query over many spaces together, and a search over many spaces sums
  each space's statistics and merges each space's rows (SEARCH-37). Each
  space costs a seek for each class the reader may read, a wake where the
  space is parked, and a message where it is on another server. Nothing
  bounds the number of spaces, which grows with a person's data and not
  with what the query asks for. A bound needs a value, a report below it
  as VIEW-94 gives for the bounds of CALL-29, and a rule for a query past
  it: refused whole, or returned for the spaces read with a mark that the
  result is partial, which XSPACE-2 allows only for an input declared as
  optional enrichment. None of these is decided.
  [Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md#4-bound-the-number-of-spaces-one-query-reads)
  gives the comparison.
- **A cascade of rules across spaces.** Rules that fire across three spaces
  take three syncs in sequence. Whether any workload needs that to be
  faster is a question for measurement, and XSPACE-14 would have to be
  reopened to answer it.
