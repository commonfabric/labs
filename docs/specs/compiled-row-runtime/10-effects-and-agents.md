# Effects and agents

Module 10 of [the runtime](README.md). It says how a pattern
reaches anything outside the engine: a fetch, a language model, a mail
server, a blob store, an agent. It covers sinks and connectors, the outbox, a
request that a derived value issues, streams to displays, and dialogs and
agents. Review it with knowledge of the language-model features, the
connectors, and the agent harness.

## Scope

An _effect_ is anything a sink does because a pattern asked. This module
fixes how a request leaves, how its response returns, and what `fetch`,
`generateObject`, `llmDialog`, and `agent` compile to.

It leaves to other modules:

- the surface an author writes, to [Pattern language](02-pattern-language.md);
- rules, their triggers, and their budgets, to
  [Queries, views, and rules](07-queries-views-and-rules.md);
- the `outbox` table and the commit, to
  [Store and commit](06-store-and-commit.md);
- every label decision, to [Labels and policy](08-labels-and-policy.md). The
  questions this module raises for the specification are rows in its
  [Rulings needed](08-labels-and-policy.md#rulings-needed);
- the dispatcher's process and its threads, to
  [Server host](11-server-host.md).

## Design

### Sinks

A _sink_ is a named destination outside the engine. A _connector_ is the
code that reaches it: it holds a credential or waits on a network. Connectors
are outside the core. The language-model service
([provider boundary](../../features/llm-provider-boundary.md)), the fetch
service, and the blob service are connectors. The operator of a deployment
[configures](../../development/cf.md#configure-services) its sinks as
_services_, each under a name.

A sink's declaration holds:

| Property | Meaning |
| --- | --- |
| Name and connector | Which connector handles a request |
| Request and response types | What the core encodes and decodes at the boundary |
| Recipient | Who learns what the sink receives: the service of the deployment alone, or everyone. It decides what a request may carry (EFFECT-2) |
| Evidence | The integrity that a response carries. Its readers and its release rules are those of the request |
| Repeatable | Whether issuing a request again changes nothing outside |
| Idempotency | Whether the sink honors an idempotency key |
| Budget class and deadline | What a request is charged to, and when it is abandoned |
| Largest response | The number of bytes above which a response fails its request |
| Rate | How many requests of one person the sink takes in an interval (EFFECT-29) |

- **EFFECT-1.** A plan declares each sink it uses by name and types. The name
  alone finds the service of the deployment, in every space, for every
  pattern and version. No space, pattern or person needs a grant or a
  binding of its own. A request whose name has no service is not sent, and
  its value reads as an error. The identity of a sink is a digest of the
  service's name, its kind and the response headers it may return, so stored
  responses stay with the service when its address changes.
- **EFFECT-2.** The recipient of a sink is a property of the sink, checked at
  the boundary. The person who asks has to be allowed to read what the request
  carries. That is enough where only the service of the deployment learns it. If
  the recipient is everyone, everybody has to be allowed to read it too, for
  example through a release rule of its label. The integrity of a request, such
  as who typed a text in it, does not count. Data without declared readers has
  no label that names the readers of its space. So a sink whose recipient is
  everyone takes requests only from a space that everybody may read, at the
  commit and again at each attempt.
- **EFFECT-3.** The core holds no credential. The server host adds the
  credential to a request after the commit that enqueued it is durable.
- **EFFECT-4.** A response is decoded against the sink's response type where
  it enters. A response that does not decode is a response of kind `error`.
  No value of the declared type exists for it. The same holds for a response
  above the sink's largest one, and no sink allows more than what the event
  of a response can carry.
- **EFFECT-5.** A check at a sink that cannot parse what it checks refuses.
- **EFFECT-6.** The only way a function reaches a sink is an effect node the
  plan declares. The compiler infers each function's effects through the
  helpers it calls, and the plan verifier checks that the declared effects
  cover every body. A view or a pure function that reaches a write or a
  non-repeatable sink is a compile error at the call.
- **EFFECT-7.** The plan's interface lists, for each sink, which fields can
  flow into a request to it. A person who installs a pattern can read that
  list before installing.

### The outbox

An effect request is a row, and its response is a later input. A request
leaves only from committed state.

A request holds its sink, its payload and the payload's digest, the label of
the payload, the principal it is issued for, an idempotency key, an expiry,
its state, and—when enqueued directly by a session event carrying a retry key
or by a local rule firing caused by one or more session events in this space
([SERVER-27, SERVER-28](11-server-host.md#the-sequencers-queue),
[VIEW-64](07-queries-views-and-rules.md#rules))—the originating session
event(s)' `(principal, target, client_event_id, created_at_ms)` retry
record(s) and settled outcome(s) (empty only for demand-wake or clock-tick
firings with no session-event ancestor).

- **EFFECT-8.** A handler enqueues a request by writing a row to `outbox`
  (including any originating session event retry record(s) and settled
  outcome(s) from that batch or carried on the local rule activation that
  ran the handler) in the transaction that commits its other writes. A
  refused event enqueues nothing.
- **EFFECT-9.** The payload's label includes the handler's branch label
  (LABEL-30). If the person of the event may not send it to the sink
  (EFFECT-2), the commit check refuses the event.
- **EFFECT-10.** The idempotency key is minted by the recipe of DATA-17 from
  the event's ingress identifier, the site, and the ordinal. An event
  delivered again produces the same request with the same key.
- **EFFECT-11.** A request is sent in six steps, each durable before the
  next:

  1. **Commit.** The request row is durable with the batch that wrote it.
  2. **Verify again.** At dispatch the dispatcher checks, against current
     state, that the payload matches its digest, that the principal may still
     send it to the sink and the sink still takes requests of this space
     (EFFECT-2), that the request has not expired or been canceled, and for the
     request of a handler that the principal may still write in the space.
  3. **Reserve.** An attempt record is written and synced (and journaled in
     [SERVER-48](11-server-host.md#configuration-deployment-and-backup)
     before step 4). It binds the endpoint, the payload digest, the
     authorization, the idempotency key, and every originating session event
     retry record and settled outcome carried on the `outbox` row so a backup
     restore restores each initiating caller's `events` retry row alongside
     the attempt (SERVER-49).
  4. **Send.** The server host adds the credential and passes the request to
     the connector.
  5. **Record.** A create-only egress record is committed: what was sent,
     where, and how it ended. The record can understate and never overstate,
     as §8.10.7 requires.
  6. **Clear and deliver.** The outbox row is cleared and the response enters
     the space as an event.

- **EFFECT-12.** The state of an attempt is in the space's database, and
  its reservation and its egress record are also in the restore journal
  ([SERVER-48](11-server-host.md#configuration-deployment-and-backup)), so
  a file restored from a backup does not forget an attempt made after the
  backup. The egress record holds the response, because a restored file whose
  outbox row is not cleared delivers it. A dispatcher that starts over the
  same database continues from what the database and the journal say:

  | Found at start | Action |
  | --- | --- |
  | A request with no attempt reserved | Dispatch from step 2 |
  | An attempt reserved, no egress record, the sink honors idempotency keys | Send again with the same key |
  | An attempt reserved, no egress record, the deployment does not have the sink any more, the sink honored idempotency keys | Leave it until the sink is back or the request expires (EFFECT-82) |
  | An attempt reserved, no egress record, the sink does not | Fence the request. It is not sent again. It is shown to the space's owner for reconciliation, and its response is of kind `unknown`. |
  | An egress record, the outbox row not cleared | Clear and deliver |

  The journal gives up the attempts of a request some time after the request
  has expired (SERVER-48). A restore from a backup that is older than this time
  can show such a request as one that was not sent. Its time is over, so step 2
  of EFFECT-11 ends it with a response of kind `error`. It is not sent again. Its
  answer is lost, and the pattern can make a new request. The deployment's clock
  decides whether the time is over, in a sweep and after a restore.

  Such a backup can also hold a response whose handler had not run yet. The
  handler runs after the restore. In a stored plan whose response handler can
  make requests (EFFECT-88), each such request has a new deadline. It is sent
  even if the handler made the same request before the loss. A deployment
  avoids this by restoring no backup that is older than the time it sets.

- **EFFECT-13.** A connector that fails or throws is an outcome. It is
  recorded for the attempt, and the sink's retry policy decides whether a new
  attempt is reserved.
- **EFFECT-14.** A response's event has an ingress identifier derived from
  the request's identifier, so a response delivered twice is one input.
- **EFFECT-83.** A space sends its requests, records the responses that have
  arrived and runs their events in short turns. A turn sends for at most 50 ms
  and records within the first 25 ms of that time, at least one of each. It then
  runs the events of recorded responses for at most 25 ms, at least one. While
  requests are left that the turn had no time to send, only every tenth turn runs
  events of responses, because a request can expire and a recorded response
  cannot. The last request, response or event of a turn can take longer. An event
  that waits for the space runs before the next of these turns, so it does not
  wait for all of them. A response counts until the space has recorded its
  timeout, so none is lost because the space was busy at its deadline. Where a
  turn runs the events of several responses or of a rule, one publication shows
  their commits together, so the pages that show them are computed once. A commit
  waits for this at most 50 ms and the step that is running then. The pages see
  the commits in the order in which they were stored. The event of a single
  response is published at once. If a rule of another space reads this one, each
  commit has its own publication, which names the person who caused it.
- **EFFECT-88.** The handler that receives a response has no state and no
  effects: it can pass the response on and do nothing else. The compiler writes
  this handler, and no author can name another one. A space refuses a new plan
  in which it has state or effects, also if another compiler made the plan. The
  reason is IDENT-14: the event of a response runs without the session that made
  the request, so a handler that can act would not have that session's limits.
  A space that already has such a plan still opens.
- **EFFECT-15.** A response carries the sink's declared integrity and never
  the pattern's. Its confidentiality is at least the request's.
- **EFFECT-16.** A handler can cancel a request that has no attempt reserved.
  Canceling a reserved attempt signals the connector and does not change what
  the egress record says was sent.
- **EFFECT-17.** A request to a sink leaves on a tick. A sink that can
  receive, in one wave, data whose label does not flow to it is given a fixed
  delay, as LABEL-55 states.
- **EFFECT-18.** Handlers do not wait. A handler that needs a response ends
  after it enqueues the request, and the response's event runs another
  handler (EFFECT-88). Work that would be a long loop in a handler is a
  sequence of events.

### Requests from derived values

An author writes a fetch or a generation as an expression, and reads its
result like any other value:

```tsx
// Shown for illustration only.
const blurb = generateObject<Blurb>({
  sink: "writer",
  prompt: `Describe the ${flavor.name} loaf in one sentence.`,
});

return <p>{blurb.pending ? "Writing..." : blurb.result?.text}</p>;
```

It reads as a reactive node. It compiles to three ordinary parts of a plan,
and the engine has no node kind for it.

1. **A request value.** A derived value: the sink and a typed payload,
   computed by the operators of any other derived value. Its canonical
   encoding has a digest.
2. **A rule.** Its trigger is: the request value has a consumer, and no
   response row exists for its key. Its handler writes a response row in
   state `pending` and enqueues the outbox request, in one commit.
3. **A response relation.** One row per key, holding a state (`pending`,
   `ok`, `error`, or `unknown`), the value or the error, and when it settled.
   The expression's value is a left join of the request with this relation,
   which [PLAN-121](03-compiler-and-plan.md) states as one instruction.

The key of a response row is the instance, the call site, the digest, the
label class of the request, and the freshness bucket where the call site
declares one.

- **EFFECT-19.** A request is issued only while its value has a consumer: a
  subscriber, a rule, or another view with a consumer, as
  [Queries, views, and rules](07-queries-views-and-rules.md) defines demand.
  A value nothing reads issues nothing.
- **EFFECT-20.** A request value with a consumer and no response row reads
  as pending. The author's expression never observes the difference between
  "not yet issued" and "issued and waiting".
- **EFFECT-21.** A sink used in a derived value is declared repeatable (D14).
  A service for models is repeatable, and so is one for web requests that
  allows `GET`, for the `GET` requests of a page. A service that takes a body
  at one address is not.
  The compiler rejects a derived value that requests from any other sink,
  and the plan verifier rejects a plan that does. An effect that changes the
  outside world is enqueued by a handler: from a person's event, from a
  rule, or from an event that a derived position issues once (EFFECT-61).
- **EFFECT-22.** A request value is computed per label class, like any view.
  Two label classes that compute the same payload hold separate response
  rows. A request whose existence is confidential to one person is kept in
  that person's partition (LABEL-44). Whoever may read a request may ask for
  it, and exactly these people read its answer.
- **EFFECT-23.** Whoever reads the value has to be allowed to send its request
  to the sink (EFFECT-2). Otherwise the request is not issued, and the value
  reads as an error that says so. A session that reads for another person
  (IDENT-24) can ask with the access of either of the two. The request has the
  access of its own principal if that is enough, and otherwise that of the
  person. A page and the service check the same facts about them.
- **EFFECT-24.** The response row is an input. It is logged, it is not
  recomputed, and reading it again issues nothing. Opening a view a second
  time does not repeat a generation.
- **EFFECT-25.** When a request value changes, its digest changes and the
  value reads the row for the new digest. Demand is counted per response
  key: the rows and consumers that currently ask for that digest in that
  label class. A request with no attempt reserved is canceled when its
  count reaches zero, and not before, so a row that moves to another
  digest does not cancel a request another row still needs. Canceling
  removes the pending row, so a later demand for the same key enqueues the
  request again. A reserved request completes, and its row stays for a
  later reader of that digest. The person who asked first can lose the
  access that sending needs. The request is then canceled before its next
  attempt, also if an earlier attempt failed, and another reader of the row
  asks for themselves.
- **EFFECT-86.** A model request can declare a key, `key` in `generateText` and
  `generateObject`, of the types that the key of `once` has
  ([LANG-136](02-pattern-language.md)). The digest covers the key as well as the
  payload, so a new key asks again with an unchanged prompt, and an earlier key
  reads the answer that was stored for it. This differs from `once` and `agent`,
  where a change under the same key sends nothing. The key's label joins the
  label of the request. The destination does not get the key.
- **EFFECT-26.** The rule coalesces: within one interval per call site it
  fires once, for the digest that is current at the end of the interval. A
  request that changes with every keystroke is issued once the person
  pauses.
- **EFFECT-27.** A call site can declare a freshness interval of at least one
  minute. The key then includes the time divided by the interval, and that
  bucket is an input of the view. When the bucket changes while the value has
  a consumer, the rule fires again. An installed plan can state a shorter
  interval, which counts as one minute. With no declared interval a response
  is reused until it is removed by retention.
- **EFFECT-28.** A request applied per row, as in a `map` over a list, is
  one rule over the collection of request values. One firing enqueues the
  requests of every row that lacks a response, in one commit. No instance and
  no commit is created per row. Where the interval's budget admits only some
  of the rows, the others are enqueued in the intervals that follow
  (EFFECT-29).
- **EFFECT-80.** A request value is computed when its consumer is evaluated,
  and again when the request is sent, from the same rows and under the
  permissions of that moment. Nothing depends on the two computations being
  equal, because the key follows from the computed value. If a row changed
  between them, the request that is sent is for the current value, which is
  the one the consumer reads next. A request whose key already has a response
  row is not sent. The rows include the members of other instances. If another
  space that the request reads is in use or sealed for a move at that moment,
  the request waits for the next interval, and its value reads as pending until
  then. A request that reads an instance on another server is not supported yet.
  It is not sent, and its value stays pending.
- **EFFECT-29.** The rule has a budget per call site and person: fuel,
  requests per interval, and what the sink charges. A sink has a rate for each
  person too, in requests per second, which covers their requests of every
  space, call and event. The budgets are for fairness and for the operator's
  cost, so they are kept in memory, and spaces that send at the same moment can
  exceed the rate of a sink by the requests of that moment. A new key costs
  nothing. Everybody without an entry of their own in the member list therefore
  counts as one person for each space. A member has budgets of their own, so an
  owner who adds keys to the list gets more of them. A request over budget is
  not issued in that interval. An event with such a request is refused as over
  budget. If a rule sent the event, it counts for the person of EFFECT-53 and
  is tried again when the next interval starts, so the call stays pending. Each
  try is one of the firings that VIEW-69 admits, and the events that wait have
  no order. Such an event is refused if it alone has more requests than the
  budget of an interval. A viewer reads an error that says so, and the
  request is issued when the next interval starts if the viewer still reads
  it. A rule reads the request as pending and is evaluated again when the
  next interval starts, as VIEW-69 holds a firing over budget. A rule that
  read the error could store it, and the error would then outlast the
  interval. At a call site whose budget admits no request, a viewer and a
  rule both read the error.
- **EFFECT-87.** A space also has a number of requests that it sends in a day to
  services that cost money: the models, a service whose entry says `paid`, and
  the harness. A day starts at midnight UTC. There are two numbers, and the
  operator can change both. One covers the requests that count for people, all of
  them together. The other one is smaller. It covers the requests of chains that
  nobody started, so that work which runs while nobody acts never uses up what
  people need. A chain that no known person began (`NOBODY`) belongs to it.
  At the number, the same happens as at a rate of EFFECT-29, and the interval is
  the day: a viewer reads an error that states the number and when the day ends,
  an event is refused with the bound `daily-calls` ([CALL-29](20-invocation-and-outcomes.md)),
  and what a rule sends waits for the next day. Nothing is stored for a request
  that waits, so its lifetime has not begun. The space stores the count, one row
  for each of the two numbers, after the commit that sends the requests. A server
  that stops between the two forgets the requests of that commit. A page whose
  request was over the number only when it was sent is evaluated again and shows
  the error too. Two kinds of work do not wait: an event that a call from another
  space sent is refused with the same bound, and an event of a person that a
  later change of somebody else replaces is refused as VIEW-95 says. A call does
  not say yet that nobody started its chain, so the called space counts its
  requests as those of a person. The work of a limited session that has closed
  counts as work that nobody started. The numbers
  limit requests and not their price, and a repeated attempt is not counted.
- **EFFECT-53.** A request that demand triggers is sent for the person who
  reads the value, and it needs no other person: a page keeps its services
  after its creator has left. It counts for this person (EFFECT-29). If a rule
  reads the value, the request is sent with the access of the rule and counts
  for the person whose event started the rule. The requests of a rule that
  nobody's event started, such as one of a clock or an import, count for the
  creator of the instance. If several people ask for the same request at the
  same time, it counts for one of them whose budget admits it.
- **EFFECT-30.** A response row removed by retention is issued again on the
  next demand. This is safe because the sink is repeatable.
- **EFFECT-82.** A failed request keeps its response row, and its value reads
  as the error. The request is not issued again until its value changes, its
  freshness interval ends, or retention removes the row. The attempts made
  before a request counts as failed are the sink's to decide (EFFECT-13).
  The failure of one row's request does not hold back another row's.
  Every stored request ends at its `expires_at_ms` or before. Its answer or
  its failure is stored in its response row also if the person for whom it
  was sent has lost their role. If this person may not read the request any
  more before an attempt is reserved, it is canceled and its row is removed
  (EFFECT-25), so a consumer that still needs it asks again. A request whose
  service the deployment does not have any more waits for that service until it
  expires. One without a reserved attempt is then canceled in the same way. A
  consumer reads a stored answer also when a new request could not be sent.
  A page and the rule that sends its requests each compute the request. A
  page can have more fuel than the rule. Storing a request costs one unit for
  the row and one per byte. If that exceeds the rule's entire budget and no
  response is stored, the page reads `Unsent` without using a rate slot.
  For other failures to store a request, the server remembers up to 256 per
  instance for one hour in memory. A failure belongs to the response and its
  label. A page reads `Unsent` for these and can still show pending for
  further failures. Each new evaluation tries again.
  Other requests can proceed. A request over the rate or waiting for a busy
  source is tried again in the next interval. A rule that reads an unsent
  request sees it as pending.
- **EFFECT-75.** The result of `fetch` for a GET is a record with the `status`,
  `ok`, which is true for a status from 200 to 299, the body as `text`, and
  `headers`. A response of any status is a result. The results of `fetchText`
  and `fetchJson` are the body alone, and for them a status outside 200 to 299
  is an error. A body that is not UTF-8 text is an error for all three.
  - The request lists the headers it reads in `responseHeaders`, at most 32
    literal names. `headers.get(name)` takes one of these names, written the
    same way, and gives `undefined` for a header that the response did not
    have. The values of a repeated header are joined by a comma and a space.
    The compiler refuses any other name.
  - The service lists the headers that it may return. A request that lists
    another one is refused before it is sent, and reads as an error. The
    connector stores only the headers that the request lists. A response or a
    refusal that is stored stays as it is. The list is part of the sink's
    identity, so another list starts without them (EFFECT-1).
  - Cookies and the headers of HTTP authentication can be in neither list, nor
    can any name that contains `cookie`, `authenticat` or `authoriz`. The
    compiler refuses the request, and the server does not start with such a
    service.
  - Each byte of a header is the character with the same number, as in the
    `Headers` of the Fetch standard.
  - The status and the headers have the label of the body.

The rule's commit is a durable write that a read caused, and the sink learns
that someone looked, and when. Both are the row "a request issued by a
derived value" in
[Rulings needed](08-labels-and-policy.md#rulings-needed), which the owner
has ruled.

### Events issued once

A derived position causes a change by issuing an event at most once for
a key ([LANG-136](02-pattern-language.md)). It is the form for work that
follows from the data and not from a gesture, and it keeps the boundary of
D14: every change, and every request to a sink that is not repeatable,
leaves from a handler's commit.

- **EFFECT-61.** An event issued once compiles to three parts that a plan
  already has. A derived value computes the event and its key. A _marker_
  relation holds one row for each key under which an event was sent, with the
  event's identifier and, once it has settled, its outcome. A rule
  ([VIEW-63](07-queries-views-and-rules.md#rules)) has the trigger that the
  event has a value and no marker exists for its key. An issue is in the space
  scope or the user scope ([LANG-136](02-pattern-language.md)). The rule of a
  space-scope issue fires for the latest state, on written rows and never on
  demand, and runs as the creator of the instance, or for an `agent` call as
  the person whose event began the chain (VIEW-90). The rule of a user-scope
  issue fires for one user at a time, on that user's own act: a commit of
  theirs after which the event has a value for them, or a subscription of
  theirs that starts to read the call's value while it has one and they may
  write to the space. That is the demand transition of VIEW-63 taken for that
  user alone. A subscription reads the calls of every list in its template,
  including one that a condition hides at the time. The rule runs as that user.
  Its handler writes the marker and sends the event, in one commit, with an
  identifier minted from the marker (DATA-17), so the event is admitted once
  however often the firing is delivered (VIEW-65). The key is the instance, the
  call site, the owning row, the user in the user scope, and the author's key.
  A value of a literal union contributes its text to the author's key. Adding
  another text leaves markers under these keys valid. If no such marker is
  found, the engine looks for a marker under the text's current position in
  the union. After reordering, a marker stored by position can match a
  different text or go unmatched. The key holds no digest of the event and
  no label class. The event is
  computed once, by the firing's handler, as the firing's acting principal. A
  marker is owned by the instance or the row its call belongs to (DATA-77). It
  is removed with its owner and returns with it on an undo or a recovery, and
  nothing else removes one, so no retention makes a key send twice. A marker
  whose key names a user is in that user's partition. A firing is held to the
  budget and the hop limit of every rule (VIEW-69, VIEW-70). A firing past the
  hop limit is refused, and so is one that its refusal causes, until no call
  has an event left to send. Each firing carries the label of what triggered
  it (VIEW-68), so the verb's handler writes only where that label may flow.
- **EFFECT-62.** An `agent` call ([LANG-137](02-pattern-language.md)) compiles
  to an event issued once, sent to a handler the compiler emits, and to a
  response relation as a generation has. That handler enqueues one request to
  the harness's sink (EFFECT-48). The request holds the prompt's parts, each
  with its label, the inputs as references, the names of the tools, the
  profile's name, whether progress is asked for, the result's type, the
  ceiling, and the requester, which is the firing's acting principal. Each
  part carries the firing's confidentiality (VIEW-68) and retains its own
  integrity (AGENT-50). The connector writes the request as a row of the
  `HarnessRequests` instance of the space the call is in (EFFECT-55).
  The request, what the run reads through its inputs, the progress, and
  the result are all rows of that space. The
  requester's home space holds a notice that points at the request, and
  nothing else of it (EFFECT-64). A harness takes a request only of a person
  whose chain it holds ([RUN-15](28-harness-runs-and-records.md#the-worker)),
  so a run is done by a harness to which the requester issued an `acts-for`
  delegation, which the requester's home space records
  ([IDENT-19](22-identity-and-delegation.md#acting-for-a-principal)). That
  delegation is how a person names the harness that runs their agents, and
  with it the tools those runs have. The harness follows the notices in the
  home space of each person it serves (EFFECT-64). The run reads and calls as
  the requester, within that delegation (IDENT-14). A run reads what its
  requester may read, within the delegation and the ceiling of the harness's
  profile ([AGENT-26](26-agent-harness.md)). Where the call states a ceiling
  ([LANG-137](02-pattern-language.md)), that ceiling is the response
  confidentiality of the request's row (EFFECT-55). The harness opens the
  run's engine sessions with it as their bound on reads (IDENT-17), takes the
  narrower of it and its profile's ceiling as the session's, and refuses a run
  whose prompt holds a part above it. Everything the run writes to the request
  then carries no more than the ceiling admits (IDENT-26), so a run under a
  ceiling cannot read what would make its result unreadable where the ceiling
  says it must be readable. With no ceiling stated, the result and the
  progress carry the label of what the run read. Where not everyone may read
  the request's space, the prompt and the inputs carry the label of what that
  space governs (D38). A stated ceiling then admits what the space governs
  too, the harness reads the request in a session bounded by the requester,
  and what the run writes back needs no label for what the space already
  governs. A profile whose ceiling does not admit that label ends the
  request before the first model request, and the error says which settings
  prevent it. An input reaches the run as a
  handle ([AGENT-37](26-agent-harness.md)), and the run reads through it as
  the requester does. A tool the request names that the harness does not offer
  fails the run before its first model request. No part of the prompt is a
  direct command: a label's authorship states who wrote a value and not what
  it was written for. A part whose label names another person or an outside
  source is quoted material. Every other part is context, including one the
  requester wrote and one an agent wrote for them (LABEL-108, LABEL-112). The
  request gives its run no authority to change anything
  ([AGENT-30](26-agent-harness.md)). The
  result the run supplies is checked against the result's type and becomes the
  response row, and a run that fails or is canceled gives an error. A harness
  that ends a request without a run records the reason as plain text, which is
  no JSON and so no result, and the call reads it as its `error`. While no
  harness holds the requester's chain, the request waits and the call reads as
  pending. A deployment without an agent queue stores no request, and the call
  reads as the error `unsupported`. What a person is shown about a request that waits, and where they
  add a harness, is their home pattern's to decide: it has the notices in the
  home to show it from (EFFECT-64), and the engine holds nothing more for it
  ([SHARE-2](23-sharing-and-invitations.md)).
- **EFFECT-63.** Where a request asks for progress, the run is offered
  `report_progress` ([AGENT-16](26-agent-harness.md)), and the harness writes
  each message it reports to the request's row by the verb `recordProgress`,
  which only the current claimant may send (RUN-28). The row holds the latest
  milestone and no earlier one: its message, a sequence number that counts the
  reports of that run from one, and the time the server committed it. It is
  kept when the run ends. A milestone is what a model wrote after reading, so
  it carries the confidentiality that bounds every write of the run to the
  request ([IDENT-26](22-identity-and-delegation.md#acting-for-a-principal)),
  and a reader who may not read the result is shown no progress. It is text to
  show: it has the sink's integrity, it is no command, and a pattern that
  passes it into another run's prompt passes context.
- **EFFECT-64.** Each request to the harness's sink is announced in its
  requester's home space. In the commit that writes a request's row, the
  connector writes an event for the root instance of the requester's home
  space ([XSPACE-10](12-across-spaces-and-servers.md)), with the requester as
  its acting principal. The event adds a _notice_: the
  request's identifier and a reference to the request's row (DATA-16). A
  notice holds no part of the prompt, no input, and no result. A person's home
  space is found from their principal alone (DATA-90), so a harness that
  serves a person follows one view, the notices in that person's home, and
  learns of a request in any space with nothing that names the space to it. It
  reaches the request through the notice's reference, as the requester, and
  claims, renews, and records there
  ([RUN-15](28-harness-runs-and-records.md#the-worker)). The connector removes
  the notice, by a second event, when the request's row has a result or is
  canceled. The home keeps a _run_ for the request, which holds its
  identifier, the addresses of its space and its queue, and its status, so
  that the person can find a request that has ended. A third event removes the
  run when the request's row is removed. A notice or a run is a row of the
  requester's home and is read by nobody else: its values, and the fact that
  the event ran, carry the requester's private label, whatever the home's
  pattern declares. A home can run another version of the server's pattern, or
  a pattern of its owner's. The server sends the event to the verb
  `announceAgent` of the installed plan and finds the arguments `queue`,
  `requestId`, `space` and `status` by name in the lock that the plan was saved
  with. Where the requester has no home space, or its pattern has no such verb
  that takes these texts and needs no other argument and no reviewed press, no
  notice is written. The request waits in its queue, and a verb that the home
  gets later does not learn of it. An event that the home does not take stays
  with the request. That happens for example while this build refuses the
  home's plan, or where the pattern writes the notices to a field that does not
  declare the requester as its only reader. Such a field admits neither the
  notice nor the fact that a request was made in another space (PLAN-87). The
  server sends the event again, with the request's latest status, when the
  space of the request next delivers effects or is opened. A change of the
  home alone does not send it.

### Streaming

A connector can return a response in parts, as a language model returns
tokens.

- **EFFECT-31.** Parts go from the connector to the server host and from
  there to the sessions that hold a hole bound to the response, in `stream`
  messages. No part is committed, no handler runs, and no rule fires. Pattern
  code reads the response as pending until it settles.
- **EFFECT-32.** The settled response is one input and one commit.
- **EFFECT-33.** A session receives parts only if its viewer is cleared for
  the response's label, which is known when the request is issued. The check
  runs when the session's hole is mounted and again whenever the space's
  policy or grant position advances.
- **EFFECT-34.** Parts are for display only. A handler, a rule, and a derived
  value cannot read them. The host shows them as text. It does not interpret
  them as markup or load anything they name.
- **EFFECT-35.** The server host keeps the parts of an unsettled response in
  memory, so a session that mounts the hole late receives what has arrived so
  far. A server restart loses them. The request is then reconciled by
  EFFECT-12, and viewers see pending.
- **EFFECT-36.** The client applies parts once per frame.

### Dialogs and agents

A dialog and an agent are patterns in the standard library, written in the
pattern language and compiled like any other. The engine has no node kind
for either. An author applies one and reads its outputs, so it looks and acts
like a reactive node:

```tsx
// Shown for illustration only.
const helper = llmDialog({ sink: "assistant", system, tools: { addOrder } });

return (
  <section>
    {helper.messages.map((m) => <Bubble {...m} />)}
    <cf-message-input onSubmit={helper.addMessage} />
  </section>
);
```

A dialog is three things:

- **A messages relation**, owned by the instance. A row is a person's
  message, the model's message, a tool call, or a tool result, with a state.
- **A verb**, `addMessage`, whose handler appends a person's message.
- **A rule.** Its trigger is: the last message is a person's or a tool
  result, and no turn is pending. Its handler enqueues a request to the
  model's sink, with a payload built by a pure function over the messages.
  The response's handler appends the model's message and its tool calls.

- **EFFECT-37.** A turn is issued by a rule's handler, in answer to an
  event, and never by a derived value. A model's sink need not be repeatable.
- **EFFECT-38.** A dialog's state is rows. A turn in flight when the server
  stops is completed once after it starts, by EFFECT-12, with no state held
  in memory.
- **EFFECT-39.** An agent is a dialog whose rule continues while the model
  returns tool calls. Each step is one event. The rule stops at a step
  budget, at a hop limit, at an error, and when its `stop` verb is called.
- **EFFECT-40.** The model's response carries the sink's integrity, and its
  confidentiality is at least that of everything in the prompt. What
  integrity a model's output has, given what its prompt held, is the
  specification's to state. This module needs only that it is a label like
  any other.
- **EFFECT-41.** A model's output is data. It is decoded against the declared
  type, and it never becomes a reference (DATA-8). The prompt gives each row
  the model may name a short handle from a table that belongs to the turn. A
  tool call that names a handle outside that table is refused.
- **EFFECT-42.** Each dialog has a budget: turns, steps per turn, and what
  the sink charges.

### Tools

A tool is something an instance already exports: a verb, to act, or a view,
to read. The compiler writes each one's description for the model from its
declared input and result types.

- **EFFECT-43.** A tool call in a model's response becomes an event to the
  verb. Its ingress identifier is derived from the response's event and the
  call's ordinal, so a response delivered twice runs each tool once.
- **EFFECT-44.** What a model may write is decided by integrity, as
  [writes through a reference](08-labels-and-policy.md#writes-through-a-reference)
  defines. The write's integrity includes the model's output, as a value
  that flowed into the write and as the supplier of the reference it is
  written through. A field that requires a person's authorship refuses the
  write. A field whose requirement the model's output meets accepts it. A
  list of permitted tools narrows what the model is offered and grants
  nothing.
- **EFFECT-45.** Where a policy requires a person's confirmation, the tool
  call is stored as a proposal. A person's gesture commits it, as a
  [trusted action](09-client-and-rendering.md#trusted-actions) where the
  policy asks for one. The approval is evidence for that call alone.
  Its confidentiality limits apply to the arguments, which keep the
  integrity of the model's response.
- **EFFECT-46.** A tool that reads evaluates a view as the dialog's
  principal, under a ceiling the dialog declares. The result is a message
  row, and its label joins the conversation's. If the dialog's principal may
  not send a later request to the model (EFFECT-9), it is refused, and the
  dialog shows the refusal.
- **EFFECT-47.** A tool that changes the outside world is a verb whose
  handler enqueues a request to a sink that is not repeatable. It leaves once
  through the outbox.

- **EFFECT-54.** A person can delegate `propose` in their home space.
  Each row in `proposals` records a unique proposal ID, target address,
  verb, arguments, summary, the delegate's signing principal and a status.
  It starts `pending`. Only the owner's direct session with a fresh
  [trusted action](09-client-and-rendering.md#trusted-actions) can mark
  it `approved`, `rejected` or `expired`. The decision stores its
  settlement reference and reaches subscribers through the same view.
  Approval records the decision. The target verb still checks its own
  authority and evidence. The shell finds the instance by its lineage and
  offers a decision only where the server's description says that it supplies
  the plan ([READ-4](19-interface-and-reads.md#describing)). The evidence
  names the plan and the instance that the person was shown. These verbs have
  no template. The verb's number is the action node of the evidence, the
  proposal ID and the settlement reference are its inputs, and it discloses
  no binding. The server accepts it only from a delivery of the `proposals`
  view. Every verb except `propose` is such a decision. These rules hold for
  each release of the pattern that the deployment had published when the
  server started, since a Home can run an earlier one. The newest release can
  differ from the plan in the server's code as well, because its lock reserves
  the numbers of all earlier releases. Where the deployment has lost the plan
  or the lock of a release, the server starts, logs this, and refuses every
  verb of that release.

### The agent harness

An agent that runs outside the engine, under
[the agent harness](../agent-harness/README.md), is a principal with a
session. It calls verbs and reads views through the protocol a browser uses,
and the server treats its events as it treats any session's.

- **EFFECT-48.** A pattern starts a harness task by a request to the
  harness's sink. That sink is not repeatable, so the request comes from a
  handler: one an author wrote, or the one an `agent` call compiles to
  (EFFECT-62).
- **EFFECT-49.** What the agent writes arrives as events from its own
  session, with its own principal and integrity. The harness's enforcement of
  what the agent may observe stays as its specification states.

- **EFFECT-55.** The harness connector runs in the server. It reserves the
  outbox request and inserts it once by request ID in a local instance of
  the engine's `HarnessRequests` pattern. The row bears the sink's integrity.
  A prompt taken directly from a person's authenticated event keeps that
  person's authorship. Generated text gains no such witness. Neither is a
  direct command to the run (RUN-15).
  The row's `requester` is the outbox principal in both cases. Workers
  follow `requests` in a session for the requester (RUN-15). A configured
  signing key can `claim` a pending row or one whose lease has expired.
  The handler records `sessionKey` as `claimant`, the claim time as
  `claimedAt` and the deadline as `leaseUntil`. It appends the key and
  time to `claimants` on each claim. Only that key can `renew` before
  the deadline. Both verbs take a positive `leaseMs` that defaults to
  30,000 milliseconds and must fit the connector's configured maximum
  (300,000 by default). Only the current claimant can `recordResult`.
  The response confidentiality bounds writes to the request (IDENT-26).
  Completion supplies the durable response to the original effect.
  The server opens no connection to the harness.

  The requester ends a request with the verb `cancel` and deletes an ended
  one with `remove`. The connector admits both only in a session of the
  requester's own (IDENT-9), so neither an agent acting for the requester,
  another writer nor an owner of the space can send them. `cancel` takes a
  pending or a claimed row, whether or not its lease has expired, and leaves
  the status `canceled`, which is terminal. The original effect then has an
  error response of kind `canceled`. `remove` deletes the row, with its prompt,
  its progress and its result, once the row is completed or canceled. The
  server refuses it as busy until the response to the effect is recorded, so
  removal loses no response.

  The space orders these verbs with those of the workers. Of a cancellation and
  a result, the first to commit stands and the other is refused. After a
  cancellation commits, `claim`, `renew`, `recordProgress` and `recordResult`
  are refused, so an expired lease cannot be taken over. A claim that commits
  first does not prevent the cancellation.
- **EFFECT-84.** A request can have a _lease_, with which the harness of the
  person who asked takes it from the space that asked. A lease is a row of the
  space's store beside the outbox request. It records who holds the request and
  until when, how often it was claimed, the holder's latest milestone, and the
  result. The space instance shows the leases in the view `requests` and
  changes them with these verbs:

  | Verb | Arguments | Admitted |
  | --- | --- | --- |
  | `claim-request` | `requestId`, `leaseMs?` | If the request waits or its lease has ended |
  | `renew-request` | `requestId`, `leaseMs?` | From the holder, before the lease ends |
  | `report-request` | `requestId`, `message` | From the holder, before the lease ends |
  | `settle-request` | `requestId`, `result` | From the holder, before the lease ends |
  | `cancel-request` | `requestId` | If the request waits or is claimed |
  | `remove-request` | `requestId` | Once the pattern that asked has applied the answer |

  The holder is the session's signing key. `leaseMs` is 30,000 if absent and at
  most 300,000. The first of `cancel-request` and `settle-request` to commit
  stands. After the time for an answer has passed, only `remove-request`
  changes the lease. A lease that ends says nothing about the run, so the
  number of claims is no count of failures. Nothing is written when a lease
  ends or the time for an answer passes. A session that has the row compares
  `leaseUntilMs` and `expiresAtMs` with its clock.

  `remove-request` deletes the text of the request, the milestone, the result
  and the answer. The outbox keeps the request's key and the digest of its text,
  so the same request is never sent again. The lease keeps its label
  (EFFECT-85), and is never opened again. The files that the space keeps for a
  restore and its history hold the deleted texts until their own retention ends.

  The history of the space records each step of a lease, but not that a lease
  was opened. A store that replays the history has every lease that had a step
  (`leases.rs`, `the_steps_in_the_history_keep_their_bytes`). A lease without a
  step has to be opened again.

  The stock connector opens no lease. Its requests are rows of
  `HarnessRequests` (EFFECT-55).
- **EFFECT-85.** The view `requests` and the verbs of EFFECT-84 serve the
  person who asked, while they are a member of the space, and a session that
  acts for them
  ([IDENT-13](22-identity-and-delegation.md#acting-for-a-principal)). The view
  needs a role that can read. Such a session can send the verbs that its
  delegation names, also `cancel-request` and `remove-request`, because an
  agent has the access of its person. An owner of the space has no part in
  these requests.

  Labels decide what the view shows. The prompt, the inputs, the tools, the
  profile and the schema have the label of the request. The instance that asked
  also has the label of its existence. A lease has one label for the state, the
  claims, the times, the milestone and the result, because the course of a run
  can depend on what the run read. It is at first the label that the pattern
  declared for the answer. If the request declares no ceiling, each milestone
  and the result add the read limits that the session which wrote them stated
  when it opened (IDENT-26). Nothing takes them away again, also not a claim by
  another harness, which is admitted only because the run before it did not
  settle.

  A value that the session may not read is absent, and the rest of the row
  stays. A session that may not read the request sees no row. If the first
  milestone adds limits that a session does not meet, the state disappears for
  that session, which tells it that a run wrote something (IDENT-26). A text of
  more than 1,048,576 UTF-16 units is absent too, because no message carries it.

  The requests that wait for an answer come first in the view, the oldest
  first, and then the others, the latest first. A page of the space instance
  ends early where the values of its rows would exceed 4 MiB together, and says
  that there are more. If a request ends while a reader goes through the pages,
  its row moves, and the pages after it can leave out rows. A reader that needs
  all of them starts again with the first page.

  What a harness writes has the label that the request declared for its answer.
  A session whose read limits exceed that label writes nothing. A run without a
  declared ceiling can still report and settle, and its limits are added to the
  label of the lease (IDENT-26). Everybody who may read a request sees that it
  was removed, and knows then that the pattern had its answer. So a session can
  remove a request only if it may read the state, and one that acts for the
  person only if its read limits do not exceed the label of the request.

  A verb that is not admitted gets one of these replies (CALL-14):

  | Reply | When |
  | --- | --- |
  | `not-found` | The request does not exist, was removed, is somebody else's, or is one that the session may not read, or the delegation does not admit the verb |
  | `policy` | The session's read limits exceed the label of what it would write, the session would tell a state that it may not read, or the request no longer meets the rules of its sink |
  | `invalid` | The arguments do not have the declared form, or a lease is longer than 300,000 milliseconds |
  | `budget` | The result is larger than the sink's responses may be |
  | `guard` | The state of the request does not admit the step, or the time for an answer has passed |

  An outcome that tells the state of a request is `Undisclosed` (CALL-16) for a
  session that may not read the state, whether the step committed or not.

  A session whose bound on reads does not admit the space
  ([IDENT-17](22-identity-and-delegation.md#acting-for-a-principal)) does not
  have the view. It can still send the verbs, because a harness writes a public
  answer through a session with a public bound. Each outcome is `Undisclosed`
  for it, and it gets `not-found` in place of `policy` and `budget`. Another
  session of the harness, which reads for the person, looks up the outcome.

### Results that are large

- **EFFECT-50.** A response that is large, such as a generated image, is
  stored by the blob connector. The response row holds a content-addressed
  reference, a type, and a size. The bytes are not in the row.
- **EFFECT-51.** A client fetches the bytes from the blob service under the
  label of the row that references them.
- **EFFECT-52.** A generation is repeatable and costly, so its response row
  is kept by default. A reopened view, a retried event, and a restarted
  server each find the row and issue nothing.

### Proposed local computation for one tab

The [one-tab model control](../../plans/session-model-requests.md) would run
only inside the trusted browser boundary. The first target is an isolated
in-memory test implementation. A qualified local model would have no
network, tools, shared conversation, training, persistent cache or usage
reporting. The model and its resources would already be available before
preview. A missing model gives an unavailable control. There is no download
or external fallback on submission.

A local computation creates no effect, outbox entry or response row. It
cannot satisfy a derived request or share a result with one. EFFECT-52 still
applies to generation through a connector. Sending the same prompt to a
hosted provider would require the send path and permanent egress record
of §8.10.7 in `08-10-validation-at-boundaries.md` in the CFC specification.
A provider's retention policy cannot remove that obligation.

### Files a person uploads

A person adds a file to a space by picking it in a view. The bytes go to
the blob connector that holds large results, and a row holds a reference
to them.

- **EFFECT-56.** A _blob reference_ is a value with three parts: the hash
  of some bytes, their media type, and their size. It is what EFFECT-50
  puts in a response row, and `BlobRef` is its type in the language
  (LANG-124). It is not one of the references of
  [Data model](05-data-model.md#references): it names no row, and no
  instruction of a plan reads the bytes. A blob reference belongs to the
  space whose blob store holds the bytes. A write of one into a row of
  another space is refused at commit. What another space refers to is
  the row that holds the file (DATA-16), which each reader reads as
  itself (XSPACE-56).
- **EFFECT-57.** A client uploads bytes with a request outside the
  socket, to the server that holds the space, with the session's token
  in a header (CONN-13). The request names the space and the media type.
  The server admits it for a principal whose role in the space is
  `reader` or higher. Each space limits one file to `max_file_bytes` and
  the pending uploads of one principal to `max_pending_file_bytes`. A
  reader's uploads count against that limit while a row holds the receipt
  too. A receipt that no row claims stops counting when it lapses. The
  write of the reference needs the role of the destination. A storage
  failure gives a server fault with its cause in the server log. The server refuses
  an upload over the size before it stores the bytes. The blob connector
  stores the bytes once under their hash, and the server returns a
  _receipt_: a keyed token (CLIENT-64) over the space, the principal,
  the hash, the media type, the size, and a time at which it lapses. The
  response is the same in bytes and in what it does whether or not the
  store already held those bytes.
- **EFFECT-76.** A client may instead give the server the web address of a
  picture, in the body of a request that is authenticated as an upload is.
  The server downloads the picture, stores it as an upload of the session's
  principal, and returns a receipt as for an upload. The receipt's code also
  covers that the server downloaded the file, so the label of the stored
  picture says so (LABEL-105).
  - A person and a session that acts for one may both make the request. The
    owner ruled on 2026-12-25 that an agent's request for a picture is treated
    as its request for text. An agent chooses the address itself and could
    write into it what it has read. As for text, that is checked where the
    agent runs: a tool of the harness that asks for this download has the
    destination `open-internet` in its profile entry, so AGENT-56 applies to
    it as to `web_fetch`. No tool of the harness asks for it yet. **The server
    makes no such check**, since it does not know what the agent has read. The
    host lets no pattern supply the address (CLIENT-92).
  - The server checks the role before it resolves the address, and again before
    it stores the file.
  - The request is a GET with no cookie, credential, referrer or body, over
    HTTP or HTTPS. Its `User-Agent` is the same for every person and server.
    The server resolves the host itself, refuses the address unless every
    answer is a public address that is on none of its own networks, and
    connects to the answer it checked. It does the same for each redirect,
    and follows at most five.
  - The server reads no more than one file's size allows, and stops after 30
    seconds or when the session closes. It makes one such request at a time
    for a principal, and at most 16 at a time in all. A name lookup that the
    operating system cannot stop counts until it ends.
  - The bytes decide whether the reply is a picture, and which media type the
    file has. PNG, JPEG, GIF and WebP are pictures here. SVG is not, because
    an SVG document can hold text and script. The type that the reply
    declares decides nothing.
  - A refusal says whether the reply was too large or was no picture. It
    gives one answer for an address that is not public, a host that does not
    answer, and a reply with an error status. No event, label or log has the
    address, and the response does not repeat it.
- **EFFECT-58.** An event's argument of type `BlobRef` that a client
  supplies carries a receipt. Admission verifies the receipt's code, and
  that it names this space and the acting principal and has not lapsed.
  An argument with no receipt that holds is refused as an argument of the
  wrong type. A client therefore cannot turn a hash it learned into a
  reference that a row holds. A blob reference that a handler read from
  a row of the space needs no receipt: copying it to another field is a
  flow of a value, checked as any flow is.
- **EFFECT-59.** A client fetches bytes by naming where it was sent the
  reference: the instance, the view, the row, and the column, with the
  session's token in a header. The server evaluates that value for the
  session's principal at that moment (DATA-11) and returns the bytes of
  the reference it holds, whole or as a range. Where the value was read
  from another space (XSPACE-56), the bytes come from the store of the
  space the reference belongs to (EFFECT-56), and the principal needs a
  role that reads in that space at that same moment. If the server
  cannot evaluate the value because a space that the value reads is
  unavailable, it asks the client to repeat the request. For a value the
  principal may not read, a value that holds no reference, and bytes the
  store no longer has, it returns the refusal of DATA-61 in equal bytes.
  No request names a hash, and no location holds a token. The response
  states the stored media type and tells the browser to infer no other.
  This is how EFFECT-51 serves a large result too.
- **EFFECT-60.** The space's store counts the fields that hold each blob
  reference, in the transaction that writes or removes one. The blob
  connector keeps bytes while that count is above zero. It removes bytes
  that no field holds within the deployment's retention time, counted
  from the removal of the last field, or from the lapse of the receipt
  for bytes that no row ever held. Removing the last row that holds a
  file therefore removes the file's bytes. A row brought back by an undo
  or a recovery after its bytes were removed holds a reference whose
  fetch is refused (EFFECT-59). The retention time is not shorter than the
  history window (STORE-64), so an undo also brings back a file.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A request is sent with a payload whose label exceeds what the destination may receive | EFFECT-2, EFFECT-9, step 2 of EFFECT-11 | T-EFFECT-1 | C-104 |
| An attempt in flight is marked in memory only, so a new dispatcher over the same store sends it again | EFFECT-11, EFFECT-12 | T-EFFECT-2 | C-104, A-239 |
| A transport that throws leaves a request stuck, with no record | EFFECT-13 | T-EFFECT-3 | C-104 |
| A send of unknown outcome to a sink without idempotency is repeated | EFFECT-12 | T-EFFECT-2 | A-149, A-239 |
| Requests are enqueued and no dispatcher ever runs | T-EFFECT-17 as an acceptance rule | T-EFFECT-17 | C-104, C-166 |
| A test's name claims revoked-authority coverage that its body does not have | T-EFFECT-4 states its cases | T-EFFECT-4 | C-104 |
| A function reaches a write or a sink through a helper, and nothing reports it | EFFECT-6 | T-EFFECT-7 | B-113 |
| No judgment exists, before a pattern runs, of which data can reach which sink | EFFECT-7 | T-EFFECT-7 | B-053 |
| A reactive computation performs a durable write or starts outside work with no initiating event, no retry rule, and no durable result | EFFECT-21, EFFECT-24, EFFECT-37, EFFECT-52 | T-EFFECT-5, T-EFFECT-15 | B-114 |
| A generation runs again each time a view is opened or an event is retried | EFFECT-10, EFFECT-24, EFFECT-52 | T-EFFECT-5, T-EFFECT-15 | B-114 |
| A long loop in a handler holds the space's sequencer | EFFECT-18, EFFECT-39 | T-EFFECT-12 | A-344 |
| Many responses arrive together, and every event of the space waits until all are stored | EFFECT-83 | T-EFFECT-24 | None |
| Two harnesses of a person carry out one request, or somebody else's harness takes it | EFFECT-84, EFFECT-85 | T-EFFECT-25, T-EFFECT-27 | None |
| The state of a run shows a session something that it may not read | EFFECT-85 | T-EFFECT-26 | None |
| A stream's clearance is checked when a viewer subscribes and never again | EFFECT-33 | T-EFFECT-10 | C-166 |
| Streaming is specified against a model of a stream, with no connector, no network, and no frame | T-EFFECT-10, T-EFFECT-17 | T-EFFECT-10 | C-166 |
| The timing of a request reveals data that does not flow to its sink | EFFECT-17, LABEL-55 | T-EFFECT-8 | A-115 |
| What each viewer may send is interned with data classes, and classes multiply with every set of viewers | EFFECT-2, LABEL-8 | T-LABEL-15 | A-019 |
| A value with no parsable destination is admitted to a sink | EFFECT-5 | T-EFFECT-1 | C-161 |
| A response from outside is used with no check of its type | EFFECT-4 | T-EFFECT-14 | B-002 |
| A sink response, a row per message, or a commit per token is stored as derived state | EFFECT-31, EFFECT-32 | T-EFFECT-10 | A-034 |
| Two rows share one pending request, one of them moves to another digest, and the request the other still needs is canceled and never issued again | EFFECT-25 | T-EFFECT-5 | D-009 |
| A request issued on demand or on a freshness interval never fires, because nothing was written and a rule fires only on written rows | VIEW-63 | T-EFFECT-5, T-EFFECT-16 | D-025 |

## Tests

External connectors in these tests run as processes on sockets and record
what they receive. The harness connector runs inside the server (EFFECT-55).

- **T-EFFECT-1. What a person may send.** An event is refused if its request
  carries a value that its person may not read, or one with declared readers
  for a sink whose recipient is everyone. If the service of the deployment was
  the only recipient at commit, and everyone is before dispatch, a request with
  declared readers is not sent. A request whose destination cannot be parsed is
  not sent. The connector records nothing in each case.
- **T-EFFECT-2. Crash at each step.** The server is killed after each of the
  six steps of EFFECT-11, and a new process is started over the same
  database. A sink that honors idempotency keys records one logical request.
  A sink that does not is sent nothing more, the request is fenced, and its
  response is `unknown`.
- **T-EFFECT-3. A failing connector.** A connector that throws, one that
  times out, and one that closes its socket: each attempt has a recorded
  outcome, retries follow the sink's policy, and no request is left without a
  state in the database.
- **T-EFFECT-4. Authority at dispatch.** Between commit and dispatch: the
  space of a request to a sink whose recipient is everyone becomes private,
  the principal loses its role, the request is canceled, and the request
  expires. In each of the four cases nothing is sent and the response is an
  error.
- **T-EFFECT-5. Demand.** With no consumer, zero requests. A consumer
  appears: one request. A second consumer of the same label class: still
  one. A consumer of another label class: a second request. The consumer
  leaves before an attempt is reserved: the request is canceled. The view is
  opened again after the response: zero requests. Two rows at one call site
  ask for the same digest, and one changes to another digest before an
  attempt is reserved: the request is not canceled. A row changes from one
  digest to another and back before an attempt is reserved: one request is
  pending for the first digest at the end. The person who created the
  instance leaves the space while the service works: the page shows the
  answer, and the next request is sent for the owner. The operator removes
  the service while a request waits: its value reads as an error.
- **T-EFFECT-6. A request that changes quickly.** Twenty changes to a request
  value in one second issue the number of requests the coalescing interval
  allows. The value never shows a response for a digest other than the
  current one.
- **T-EFFECT-7. Effects in the wrong place.** A derived value that requests
  from a sink not declared repeatable fails to compile, and a plan built by
  hand with that shape is rejected by the verifier. A view that reaches a
  write through two helpers fails to compile at the call. The interface of a
  compiled pattern lists each sink with the fields that reach it.
- **T-EFFECT-8. Paired worlds at a sink.** Two states that differ only in
  data that does not flow to a sink: the connector records the same requests
  at the same ticks.
- **T-EFFECT-9. Per row.** A generation applied to each of 50 rows issues 50
  requests from one rule firing and one commit, and creates no instance. One
  more row issues one more request. With 100 rows and a budget of 64 requests
  per interval, one commit issues 64, and one commit in the next interval
  issues 36 with no other event.
- **T-EFFECT-23. Answers stored with no viewer.** A pattern sends the answer
  for each row to a verb by `once`. A client adds 100 rows and closes. One
  request is issued for each row, in the commits of T-EFFECT-9, and every
  answer is stored in its row. One more row issues one more request. A failed
  request is stored as its error and holds back no other row. A row edited
  while its request is in flight issues a second request, and only the second
  answer is stored. A row by another author issues only its own request.
  Where all rows ask with the same prompt and the text as the key, rows with
  equal texts share one request. An edited text asks once more, and the model
  service gets no key.
- **T-EFFECT-24. Events between responses.** Three responses have arrived, and a
  turn has time for one. An event that waits for the space runs after the first
  and after the second. A delivery of 17 responses, more than one turn reads,
  goes on until all are stored. A turn with no time left sends or refuses one
  request and records one response, and the next turns do the rest. With 23
  requests to send and three responses, such turns run the events of the
  responses in turn 10, 20 and 23. A response that arrived, with or without
  chunks in front of its end, is stored also when its deadline passed before its
  turn. The timeout of one request does not take the place of a request that waits
  to be sent.
  A handler adds ten rows, and each sends an event. The space publishes once
  where a commit may wait an hour for the next one, and at least ten times where
  it may not wait.
- **T-EFFECT-10. Streaming.** During a stream of 500 parts the store's
  binding counts zero commits and no handler runs. A viewer who is not
  cleared receives no part. A grant revoked during the stream stops delivery
  to that viewer. A session that mounts the hole late receives the parts so
  far. A part that contains markup is shown as text.
- **T-EFFECT-11. A dialog.** `addMessage` issues one model request. A server
  restart during the turn completes the turn once. A tool call that names a
  handle outside the turn's table is refused. In one turn, a tool call that
  writes a field requiring a person's authorship is refused and one that
  writes a field the model's output satisfies is accepted. A proposal
  confirmed by its principal's gesture keeps the model's integrity. It
  cannot supply a person's authorship or approve another call.
- **T-EFFECT-12. An agent's bounds.** An agent whose model always returns a
  tool call stops at its step budget. `stop` ends it between steps. Other
  events to the space commit between its steps.
- **T-EFFECT-13. A tool that reads.** After a tool reads a row whose label
  does not flow to the model's sink, the next request to the model is
  refused, and the dialog shows the refusal.
- **T-EFFECT-14. Decoding.** A response that does not match the declared
  type yields a response of kind `error` and no value of that type. A header
  that the request and the service list arrives, with the values of a repeated
  one joined. One that the request does not list and `Set-Cookie` do not. A
  request for a header that the service does not list is not sent.
- **T-EFFECT-15. Once.** A generated image: the view is closed and reopened
  during generation, the event that started it is delivered again, and the
  server restarts. The connector records one generation, and the row holds a
  reference and no bytes.
- **T-EFFECT-16. Freshness and budget.** With a declared interval, a bucket
  change with a consumer issues one request, and without a consumer issues
  none. A call site over its budget issues nothing and reads as an error. The
  creator of an instance leaves the space. A member and two visitors then open
  a page that asks for each of three rows together with a note that only its
  viewer may read. Every page shows its three answers, and nobody else may read
  them. No second has more than the rate of the call for the member, or for the
  two visitors together.
- **T-EFFECT-21. An agent run from a derived value.** A pattern calls `agent`
  for each task, and a harness for tests follows the requests. Ana adds a task
  with no view open: one request row is written with Ana as its requester. A
  harness that holds Ana's chain claims it, and one that holds only Ben's does
  not. The run's result is the call's value for every reader who may read it.
  The task's text, which Ana authored, is context, and so are the same words
  composed into one string with other text. A changing call the run makes on
  either is refused, and its result is still written. Ben marks Ana's task
  ready: the run is Ben's, Ana's text is quoted material to it, and it
  changes nothing. Editing the text starts no second run, and changing the key
  starts one. In a deployment without an agent queue the call reads as the
  error `unsupported`. With a queue and no harness that holds the requester's
  chain, it reads as pending, and a harness that is given the chain later
  claims the request. The plan holds no request to the harness's sink in a
  derived value. A run given a list through `inputs` reads its rows as the
  requester, a row the requester may not read is refused to it, and the
  request's label holds nothing of the list. A request that names a tool the
  harness does not offer reads as an error, with no model request sent. A run
  that reports three milestones leaves the third on the row with the sequence
  number three, the call's value shows each in turn while it is pending and
  the third after the result, and a reader who may not read the result is
  shown none. A harness that has lost its claim cannot record progress. A call
  with no declared ceiling, made by a person who also holds a private note,
  gives a run that reads the note and a result only that person may read, and
  a run that read nothing private gives a result every reader of the space may
  read. The same call with a ceiling that names the space gives a run that is
  refused the note and a result every reader of the space may read. A prompt
  part above the ceiling fails the run with no model request. A request made
  in a space that nothing named to the harness is claimed, through the notice
  in the requester's home. That home holds the request's identifier and a
  reference to its row, and no prompt, input, or result, and the notice is
  gone once the result is recorded. A requester with no home space has a
  request that waits. With `PerUser` around the result type, Ana and Ben each
  get a run on their own harness when each first opens the view, each result
  is in its owner's partition and is shown to its owner alone, and Cy, who
  never opens it, has none. Dee, who may read the space and not write in it,
  reads the call as pending and then as an error with the refusal's reason,
  and no request row is written for Dee.
- **T-EFFECT-17. End to end.** For each connector the product ships, one
  request goes from a pattern's source through the compiler, the commit, the
  dispatcher, the connector's process, and back to a hole on a screen in a
  browser.
- **T-EFFECT-20. An upload.** A writer uploads a picture and sends its
  reference to a verb that stores a row, and a second member's session
  fetches the bytes through the row's view, whole and as a range. An
  event whose `BlobRef` argument carries no receipt, a lapsed one, one
  issued to another principal, or one issued for another space is
  refused. A reader uploads a picture to their draft and cannot store
  it in a shared list. The limit applies separately to each person.
  A full disk gives a server fault. An upload without a role or over
  the size bound is refused before its bytes are stored. Two principals upload
  the same bytes: each response equals in bytes the response for bytes
  the store did not hold, and the store holds one copy. After the row is
  removed and the retention time has passed, the bytes are gone and a
  fetch is refused, and bytes that no row ever held are gone after their
  receipt lapses. A write of the reference into a row of another space
  is refused at commit. The server has no route that takes a hash. After
  the member's role is revoked, its fetch is refused in equal bytes with
  a fetch for a row that never existed.
  A page that shows a file of another space gives its bytes to a reader
  with a role in both spaces, and refuses a reader without one in the
  other space.
  A writer has the server add a picture by its address, and its event stores
  the file that a second member fetches. The label of the stored picture says
  that it is from the web, and no part of it is the address. An address on the
  server's own machine or a private network, one that redirects there, a reply
  over the size bound, a reply that is not a picture, and a reply with an error
  status each store nothing, and the server connects to no address that is
  not public. The server makes no request for a `reader`, or while it already
  makes one for the same principal. It makes one for a session that acts for a
  writer.

- **T-EFFECT-18. Home decisions.** An agent acting for the owner with
  permission to propose subscribes and submits proposals. It cannot decide
  them. An unsigned owner decision fails. Signed approval, rejection and
  expiration by ID each reach the agent's open subscription. The shell signs
  each decision together with its event. Evidence for another proposal, for
  another verb, or from another view is refused. So is a decision by an
  agent whose scope admits the verb, and a second use of the same evidence,
  before and after a restart. A Home that runs an earlier release refuses
  the same calls. It accepts no verb once the deployment has lost the lock or
  the plan of that release. A signed decision that names no argument is refused
  as well.
- **T-EFFECT-19. Harness delivery.** A handler enqueues a person's prompt.
  Check the local row's sink and authorship integrity, with no outgoing
  connection. Two worker clients race to claim it. Only the winner
  can renew or complete it. After expiry the other worker claims the
  request, renews and completes it. The displaced worker can do neither.
  Reopen the store and check the response, attempt count and delivery to
  the requesting handler.
- **T-EFFECT-22. Canceling a harness request.** With a public and with a
  private response, the requester cancels a queued request, a claimed one and
  one whose lease has expired. No worker can claim, renew or complete any of
  them, and each effect's response is `canceled`. A cancellation is sent
  together with a claim, and the request ends canceled in either order. One is
  sent together with a result, and exactly one of the two commits. An agent
  acting for the requester, another writer and that writer's agent are refused
  both verbs. A request that has not ended cannot be removed. After every
  request is removed the queue is empty and the responses remain.
- **T-EFFECT-25. One harness of the person carries out a request.** A space has
  a leased request of Ada. Ada reads it as waiting, with its prompt. Ben, who
  can write in the space, and Ben's harness see no row, and their verbs find no
  request. The verbs of a harness that may read Ada's private values are
  refused, because the pattern declared the answer public. Ada's first harness
  claims the request, and the claim of the second is refused. Only the holder
  of the lease can renew, report and settle. After the lease ends, the second
  one claims the request, and the first can do nothing more. A milestone that
  is sent twice as one event counts once. Ada reads the milestone and the
  result. A lease above 300,000 milliseconds is invalid, a result above the
  sink's limit is refused, and so is a removal before the pattern has the
  answer. After that a harness removes the request, the other one gets the same
  outcome for the same event, and nobody finds the request again.
- **T-EFFECT-26. A delegation limits what a harness sees and does.** A request
  names no read ceiling. A session whose delegation names no verb reads the
  state and claims nothing. A harness that may read only public values claims
  the request. Its run, which may read Ada's values, reports. The harness then
  sees the prompt, and neither the state nor a milestone, also not one that it
  reports itself. It cannot remove the request. A session of Ada herself that
  reads only public values also sees no state and cannot remove it. A second
  harness that may read only public values takes the request over after the
  lease has ended, and sees no more. The outcomes of the verbs of both are
  undisclosed, those that commit and those that are refused, also to another
  session that sends the same event. Ada reads the milestones and the result.
- **T-EFFECT-27. A canceled request takes no result.** An agent that acts for
  Ada cancels a request that a harness holds. The harness can neither settle
  nor claim it, and the view shows it as canceled. It also does so if the
  prompt is longer than a message can carry, and leaves the prompt out.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) defines the expressions an
  author writes for a fetch, a generation, a dialog, and an agent.
- [Compiler and plan](03-compiler-and-plan.md) emits the three parts of a
  derived request, the effect declarations, and each tool's description.
- [Core execution](04-core-execution.md) verifies that declared effects
  cover bodies and accepts responses through `deliver`.
- [Data model](05-data-model.md) gives the recipe for request and response
  identity.
- [Store and commit](06-store-and-commit.md) owns the `outbox` table, attempt
  records, egress records, and the ingress identifiers of responses.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines demand,
  rules, coalescing, and budgets.
- [Labels and policy](08-labels-and-policy.md) checks ceilings, labels
  responses, and decides what a model's output may write.
- [Client and rendering](09-client-and-rendering.md) carries `stream`
  messages to holes and hosts confirmations.
- [Server host](11-server-host.md) runs the dispatcher, holds credentials,
  and relays streams.
- [Search](15-search.md) requests embeddings as derived values, and its
  vector index is a consumer of each row's request.

## Rulings needed

This module states no rule of its own. It depends on these rows of
[Rulings needed](08-labels-and-policy.md#rulings-needed), each of which the
owner has ruled: a request issued by a derived value, a rule's event
carrying its trigger's label, and writes through a reference with the
supplier's integrity counted.

## Open questions

- **What an agent writes into a web address.** What an agent has read should
  mark what it writes, so that the server can compare an address that the
  agent writes with the open internet itself. This is one piece of work for
  text and for pictures (EFFECT-23, EFFECT-76), and neither waits for it.
- **Read-only access to SQLite for connectors.** A connector may need to
  read a space's data from outside the engine. If it does, it reads a
  snapshot through an interface that enforces labels, and never the store's
  file. No such interface is designed here.
- **The write a read causes.** A viewer's demand produces a commit in the
  space. The default is that the response row is written in the partition
  its request's label class is kept in (EFFECT-22), the space's for a
  class the audience shares and the viewer's for a request confidential to
  one person, and carries the request's label. Whether that is right is
  looked at again once the workloads run.
- **What the sink learns.** A sink sees that a request was made and when.
  For a request per viewer it may also learn who looked. Issuing on demand
  is permitted only for a repeatable sink (EFFECT-21). Whether a service has
  to state more is looked at again once connectors exist.
- **The freshness bucket.** Whether buckets are aligned across call sites or
  offset per call site changes how many requests leave at a boundary, and
  what their timing reveals.
- **The coalescing interval** has no default yet.
- **Retention of response rows**, and what a space pays to keep them.
- **Parts lost at a restart.** EFFECT-35 shows pending after a restart.
  Whether a connector can resume a stream is per connector.
- **Files and a restored space.** A backup of a space is one file
  (SERVER-46) and holds no file's bytes. Whether a restore brings back
  bytes that were removed after the backup, and how long the blob
  connector keeps bytes for that, is not designed. EFFECT-60 refuses the
  fetch until it is.
- **A connector that reads a file.** A request that asks a service to
  transcribe or summarize an uploaded file would carry a blob reference
  in its payload. How the connector is given the bytes under the
  request's label is not designed.
- **The size of one file, and uploads that resume.** The size bound is
  configuration with no default, and EFFECT-57 sends a file in one
  request.
- **A name without a service.** What a person sees when a pattern asks for a
  service that the deployment does not have is a product decision. The value
  reads as an error (EFFECT-1).
