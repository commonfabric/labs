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
- rules, their triggers, and their limits on work, to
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
service ([connector timeouts](../../development/cf.md#bind-a-space-to-a-connector)), and
the blob service are connectors.

A sink's declaration holds:

| Property | Meaning |
| --- | --- |
| Name and connector | Which connector handles a request |
| Request and response types | What the core encodes and decodes at the boundary |
| Ceiling | The most confidential label a request to this sink may carry |
| Response label | The integrity and the confidentiality a response carries, beyond what the request carried |
| Repeatable | Whether issuing a request again changes nothing outside |
| Idempotency | Whether the sink honors an idempotency key |
| Prices and deadline | What a request costs (EFFECT-69), and when it is abandoned |
| Largest response | The number of bytes above which a response fails its request |

- **EFFECT-1.** A plan declares each sink it uses by name and types. Which
  concrete sink a name is bound to in a space is a binding that the
  installing principal makes, and it is a row like any other binding.
- **EFFECT-2.** A sink's ceiling is a property of the sink, checked at the
  boundary. It is not interned as a label class (LABEL-8).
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
  (LABEL-30). The commit check compares it with the sink's ceiling, and a
  request above the ceiling refuses the event.
- **EFFECT-10.** The idempotency key is minted by the recipe of DATA-17 from
  the event's ingress identifier, the site, and the ordinal. An event
  delivered again produces the same request with the same key.
- **EFFECT-11.** A request is sent in six steps, each durable before the
  next:

  1. **Commit.** The request row is durable with the batch that wrote it.
  2. **Verify again.** At dispatch the dispatcher checks, against current
     state, that the payload matches its digest, that the payload's label
     still flows to the sink's ceiling, that the principal's authority and
     grants still hold, and that the request has not expired or been
     canceled.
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
  | An attempt reserved, no egress record, the sink does not | Fence the request. It is not sent again. It is shown to the space's owner for reconciliation, and its response is of kind `unknown`. |
  | An egress record, the outbox row not cleared | Clear and deliver |

- **EFFECT-13.** A connector that fails or throws is an outcome. It is
  recorded for the attempt, and the sink's retry policy decides whether a new
  attempt is reserved.
- **EFFECT-14.** A response's event has an ingress identifier derived from
  the request's identifier, so a response delivered twice is one input.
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
  handler. Work that would be a long loop in a handler is a sequence of
  events.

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
   The expression's value is a left join of the request with this relation.

The key of a response row is the instance, the call site, the digest, the
label class of the request, and the freshness bucket where the call site
declares one.

- **EFFECT-19.** A request is issued only while its value has a consumer: a
  subscriber, a rule, or another view with a consumer, as
  [Queries, views, and rules](07-queries-views-and-rules.md) defines demand.
  A value nothing reads issues nothing.
- **EFFECT-20.** A request value with a consumer and no response row reads
  as pending. The author's expression never observes the difference between
  "not yet issued" and "issued and waiting". A held request (EFFECT-29) and
  one with a last answer (EFFECT-74) read as those requirements say.
- **EFFECT-21.** A sink used in a derived value is declared repeatable, and
  its binding says that requests triggered by demand may be sent to it
  (D14).
  The compiler rejects a derived value that requests from any other sink,
  and the plan verifier rejects a plan that does. An effect that changes the
  outside world is enqueued by a handler: from a person's event, from a
  rule with a sponsor, or from an event that a derived position issues
  once (EFFECT-61).
- **EFFECT-22.** A request value is computed per label class, like any view.
  Two label classes that compute the same payload hold separate response
  rows. A request whose existence is confidential to one person is kept in
  that person's partition (LABEL-44).
- **EFFECT-23.** The request's label has to flow to the sink's ceiling. A
  request that does not is not issued, and its value reads as an error that
  says so.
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
  later reader of that digest.
- **EFFECT-26.** The rule coalesces: within one interval per call site it
  fires once, for the digest that is current at the end of the interval. A
  request that changes with every keystroke is issued once the person
  pauses.
- **EFFECT-27.** A call site can declare a freshness interval. The key then
  includes the time divided by the interval, and that bucket is an input of
  the view. When the bucket changes while the value has a consumer, the rule
  fires again. With no declared interval a response is reused until it is
  removed by retention.
- **EFFECT-28.** A request applied per row, as in a `map` over a list, is
  one rule over the collection of request values. One firing enqueues the
  requests of every row that lacks a response, in one commit. No instance and
  no commit is created per row.
- **EFFECT-29.** Two limits can keep a request from being sent, and a request
  that either of them stops is _held_. The rule has a limit per call site and
  label class: fuel and requests per interval. A firing over it is held as
  VIEW-69 says. The payer has a budget of money for the day (EFFECT-72). A
  request that the budget does not cover is already durable in the outbox. It
  stays there with no attempt reserved (EFFECT-70), so a restarted server finds
  it as EFFECT-12 says. A held request is tried again when the interval or the
  day ends, when an amount is raised, and when a person asks again (EFFECT-75).
  Requests that a person caused are tried first, then the others, each in the
  order of their ingress identifiers and, within one firing (EFFECT-28), in the
  order of the collection. A held request that loses its last consumer is
  canceled (EFFECT-25). Its value is the last answer where there is one
  (EFFECT-74). Otherwise it reads as an error of kind `budget` that states when
  the next request can be sent. That reason carries the label of the budget's
  state, and a viewer who may not learn it is shown what VIEW-83 says.
- **EFFECT-53.** A _payer_ is the holder of the budget that a request is
  charged to. The service itself is paid by whoever holds the sink's
  credential, and no money moves between the people of a space. The payer is
  the first of these that applies:

  1. The space, where every reader of the space may read the request's label.
  2. The person in whose partition the response is kept (EFFECT-22).
  3. The acting principal of the event that caused the request.
  4. The principal of the oldest subscription that demands it.
  5. The principal that the rule runs as, for a schedule that nobody watches.

  A payer has at least the role `reader` in the space, and a principal without
  it is passed over. A request with no payer is not issued, and its value reads
  as an error that says so. The payer gives a request no authority: the send
  grant and the role it needs are those of the rule's principal.
- **EFFECT-30.** A response row removed by retention is issued again on the
  next demand. This is safe because the sink is repeatable.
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
  - The sink's binding lists the headers that it may return. A request that
    lists another one is refused before it is sent, and reads as an error. The
    connector stores only the headers that the request lists. A response or a
    refusal that is stored stays as it is, so another list needs a new sink ID.
  - Cookies and the headers of HTTP authentication can be in neither list, nor
    can any name that contains `cookie`, `authenticat` or `authoriz`. The
    compiler refuses the request, and the server does not start with such a
    binding.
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
  demand, and runs as its writer (VIEW-90). The rule of a user-scope issue
  fires for one user at a time, on that user's own act: a commit of theirs
  after which the event has a value for them, or a subscription of theirs
  becoming the first of theirs to read the call's value while it has one,
  which is the demand transition of VIEW-63 taken for that user alone. It runs
  as that user. Its handler writes the marker and sends the event, in one
  commit, with an identifier minted from the marker (DATA-17), so the event is
  admitted once however often the firing is delivered (VIEW-65). The key is
  the instance, the call site, the owning row, the user in the user scope, and
  the author's key. It holds no digest of the event and no label class: the
  event is computed once, by the firing's handler, as the firing's acting
  principal. A marker is owned by the instance or the row its call belongs to
  (DATA-77). It is removed with its owner and returns with it on an undo or a
  recovery, and nothing else removes one, so no retention makes a key send
  twice. A marker whose key names a user is in that user's partition. A firing
  is held to the budget and the hop limit of every rule (VIEW-69, VIEW-70).
  A firing past the hop limit is refused, and so is one that its refusal
  causes, until no call has an event left to send. Each firing carries the
  label of what triggered it (VIEW-68), so the verb's handler writes only where
  that label may flow.
- **EFFECT-62.** An `agent` call ([LANG-137](02-pattern-language.md)) compiles
  to an event issued once, sent to a handler the compiler emits, and to a
  response relation as a generation has. That handler enqueues one request to
  the harness's sink (EFFECT-48). The request holds the prompt's parts, each
  with its label, the inputs as references, the names of the tools, the
  profile's name, whether progress is asked for, the result's type, the
  ceiling, and the requester, which is the firing's acting principal. Each
  part carries the firing's confidentiality (VIEW-68) and retains its own
  authorship (AGENT-50). The connector writes the request as a row of the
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
  progress carry the label of what the run read. An input reaches the run as a
  handle ([AGENT-37](26-agent-harness.md)), and the run reads through it as
  the requester does. A tool the request names that the harness does not offer
  fails the run before its first model request. A part of the prompt is the
  requester's direct command only where its value carries the requester's
  authorship unchanged (LABEL-108); every other part is context, and a run
  with no direct command changes nothing ([AGENT-8](26-agent-harness.md)). The
  result the run supplies is checked against the result's type and becomes the
  response row, and a run that fails or is canceled gives an error. While no
  harness holds the requester's chain, the request waits and the call reads as
  pending. What a person is shown about a request that waits, and where they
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
  connector writes an event for the `HarnessRequests` instance of the
  requester's home space ([XSPACE-10](12-across-spaces-and-servers.md)), with
  the requester as its acting principal. The event adds a _notice_: the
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
  requester's home and is read by nobody else. Where the requester has no home
  space, no notice is written and the request waits.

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
- **EFFECT-42.** Each dialog has a limit on turns and on steps per turn. What
  its requests cost is charged to a payer's budget (EFFECT-72). A turn that
  reaches a limit, or that needs a request the budget does not cover, ends with
  an error that the dialog shows.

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
  policy asks for one, and the write then carries that person's integrity.
- **EFFECT-46.** A tool that reads evaluates a view as the dialog's
  principal, under a ceiling the dialog declares. The result is a message
  row, and its label joins the conversation's. A later request to the model
  has to flow to the sink's ceiling under EFFECT-9. One that does not is
  refused, and the dialog shows the refusal.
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
  authority and evidence.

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
  person's authorship. Generated text gains no such witness.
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

### What caused a request

A model request costs money. Some requests follow from what a person did: they
pressed a button, changed a text, or opened a page. Others are sent with nobody
acting, because an interval ended or data arrived. The two have different
limits (EFFECT-72), so the engine records which one each request is.

Three kinds of rule can send a request, and none of them decides this by itself:

- The _demand rule_ that the compiler emits for each request from a derived
  value. An author who writes `generateText` writes no rule and gets one.
- The _issue rule_ that the compiler emits for `once` and `agent` (EFFECT-61).
- A rule with a trigger of its own, such as a schedule (VIEW-71) or the rule of
  a dialog.

- **EFFECT-65.** Every event and every request has a _cause_. It is either _a
  person's act_ or _automatic_. The engine sets it, records it with the event
  or the request, and gives it to no handler or view. A pattern cannot state
  it. The cause decides which limit a request counts against and nothing else.
  It is no part of a label, it grants nothing, and it is no evidence of a
  gesture (LABEL-25).

  An event from a session is a person's act where all of these hold:

  - The session acts as the person: it has no `acts-for` link in its chain
    ([IDENT-9](22-identity-and-delegation.md#representing-a-principal)).
  - The person's role in the space is `reader` or higher. What a `sender`
    delivers is data that arrives.
  - The message states that the client sent it because the person activated a
    control, edited a value, or ran a command. An `event` and a `seal`
    (CLIENT-115) can state it, and one that is sent again after a lost
    connection keeps what it stated. A client states this for an event of a
    guest frame only where the browser reports that the person activated the
    frame just before.

  Every other event is automatic: an agent's, one that a guest frame sends on a
  timer, one that a schedule or a clock causes, and one that states nothing.
  The server cannot check the client's statement, as LABEL-59 says of gestures.
  A client that states it falsely can use the whole budget and cannot exceed
  it.
- **EFFECT-66.** A `subscribe` or a `window` is a person's act where the
  session meets the same conditions and the message states that the person
  opened the page, moved to it, or scrolled. A subscription that a client makes
  again after it lost its connection
  ([CONN-15](17-connection-and-compatibility.md#keeping-a-session)) states
  nothing, and is automatic.
- **EFFECT-67.** The cause passes to what follows:

  | What is caused | Its cause |
  | --- | --- |
  | An event that a handler sends, or a firing that a commit causes | That of the event whose handler sent it or whose commit caused it |
  | An event from another space of this server | That of the event that sent it |
  | An event or a change from another server | Automatic |
  | A response, and what its commit causes | That of the request |
  | A request a handler enqueues | That of the handler's event |
  | A request from a derived value, after a commit | That of the events whose writes match the key ranges that the request's value reads (VIEW-35) |
  | A request from a derived value that gains a consumer, or an event issued once on a person's first read (EFFECT-61) | That of the `subscribe` or the `window`, or of the event whose commit added the consumer |
  | A request from a derived value whose date, time bucket, or freshness interval ended | Automatic |
  | A request whose response row was removed by retention (EFFECT-30) | Automatic |

  Where several of these apply together, one person's act is enough to make the
  request a person's. An event in the same batch that wrote nothing the request
  reads does not count. A change that reaches a derived value through an export
  of another space on this server has the cause of the event that made it.

  The firing of a demand rule is written with its cause, as every firing is
  (VIEW-65). It keeps that cause while it is coalesced (EFFECT-26) or held
  (EFFECT-29), so a request that a person caused stays a person's when a later
  evaluation, a timer, or a restart sends it. If a person's act asks for a
  request that is waiting as automatic, it becomes a person's. The reverse does
  not happen.
- **EFFECT-68.** A person's act is the cause of at most 16 requests in
  sequence, where each follows from the response of the one before. The engine
  counts them, as it counts firings (VIEW-70). A later request in the sequence
  is automatic. It is not refused for this. Where a request follows from
  several responses, the longest sequence counts. The steps of a dialog count,
  and the person's next message starts a new sequence.

An invented example. A bakery's page has a question field and a derived value
`generateText({ prompt: "Answer for our customers: " + question })`. A baker
types a question, and a handler stores it. The demand rule fires because that
event wrote what the prompt reads, so the request is a person's. If the call
also has a freshness interval of one hour, the request an hour later is
automatic. If the baker opens the page the next morning, the request is a
person's again.

The cause is carried, and not read from the integrity of the request's inputs,
because integrity states who vouches for a value and not what led to an
evaluation:

- In the example the prompt is composed, and `AuthoredBy` does not survive
  composition (§3.1.6.1 in `03-core-concepts.md`). The request would count as
  automatic though the baker had just typed the question.
- When the interval ends, the inputs and their integrity are the same as when
  the baker typed.
- A baker who presses "summarize" on imported orders authored none of the
  request's inputs. A baker who removes an order leaves no value that could hold
  integrity.

The specification keeps the two apart as well. §3.4 defines control integrity
as what must be trusted to believe that a side effect occurred, and forbids a
runtime to copy it automatically into the integrity of values. What this design
takes from the existing evidence is where a cause starts. The authenticated
session and the signed event (LABEL-111) say whose act it is.

### What requests may cost

- **EFFECT-69.** The binding of a sink that charges states its prices in US
  dollars, for each model it allows and each counter that the service bills,
  such as input tokens, cached input tokens, and output tokens. A price can
  depend on the length of the prompt. The table has a version. A sink that
  charges nothing states a price of zero. The server refuses a binding that
  allows a model and states no price for it, so no request is sent at an
  unknown price. The binding also states the largest number of output tokens
  for a request that names none. It also states the most that each other
  counter can reach in one request, and the server refuses a binding with a
  counter that has no such bound. Amounts are whole millionths of a dollar,
  rounded up for each attempt.
- **EFFECT-70.** Step 3 of EFFECT-11 reserves the most the attempt can cost, and
  step 5 replaces that amount by what it did cost:

  1. The reservation counts the input tokens at the highest price the request
     could have for them, the largest number of output tokens, and the bound of
     every other counter. The connector counts the input tokens itself and
     sends the payload nowhere to do so. Where it cannot, each byte of text
     counts as one token. The check against the budget and the reservation are
     one transaction with the attempt's record. An attempt the budget does not
     cover is not reserved, nothing is sent, and the request is held
     (EFFECT-29).
  2. The egress record holds the counters that the service reported, the cost
     computed from them, and the version of the price table. The cost is
     charged in full. If a service bills more than the reservation, the amount
     used can therefore exceed the budget by the difference, and the next
     request is held.

  An attempt that ended before the connector sent anything costs nothing. An
  attempt costs its whole reservation where the service reported no usage,
  where it used a model that has no price, and where the outcome is `unknown`.
  A second attempt reserves its own amount.
- **EFFECT-71.** The amount used is kept in the space's database, and changes
  in the transaction that writes the reservation or the egress record. A
  restarted server therefore continues with the same amount. Both records are
  also in the restore journal, each with its amount, payer, day, and cause
  ([SERVER-48](11-server-host.md#configuration-deployment-and-backup)), so a
  space restored from a backup counts what it spent after the backup. A day is
  a day in UTC. An attempt belongs to the day in which it was reserved, also
  where it settles on the next one.
- **EFFECT-72.** A _budget_ limits what one payer (EFFECT-53) pays for one
  space in one day. It has two amounts: a total, by default $2.00, and within
  it the _automatic share_, by default $0.50. A request that a person caused is
  sent while the total covers it. An automatic request is sent while the total
  and the automatic share both cover it. So automatic requests leave at least
  $1.50 of the default budget to people, and people can use all of it.

  Every request to a sink that charges counts, whatever enqueued it: a demand
  rule, a handler, `once`, a dialog, or the index of a search. EFFECT-73 says
  what limits the runs of the agent harness. The limits of EFFECT-29 for one
  call site apply as well.
- **EFFECT-73.** The model calls of an agent's run leave from the harness and
  not from this server, and the holder of the harness's credential pays for
  them. The sink to the harness therefore has a price of zero here, and the
  harness keeps a budget of the same form for each requester, space, and day,
  with the same defaults ([AGENT-10](26-agent-harness.md)). The connector
  writes the request's cause on its row, readable by whoever may read the row.
  A harness claims a request while its budget covers one, and the run's limit
  on cost is the smallest of the profile's limit and what the budget still
  covers. A request that no harness claims yet waits, and its call reads as
  pending (EFFECT-62). A request that waits has reserved nothing.
- **EFFECT-74.** Where a call site declares a freshness interval and the
  current bucket has no response of state `ok`, the value is the last one: the
  latest `ok` response with the same instance, call site, digest, and label
  class. The value is available (VIEW-79). It states when that response
  arrived, to the second, and why there is no newer one: the request is
  pending, held by the budget, or failed. A page can therefore show the last
  answer with its age while a new one is awaited and while the budget is used
  up. An answer to another digest is never shown, because it answers another
  question. A prompt that contains the date has a new digest each day and so
  has no last answer. Retention keeps the last answer while the value has a
  consumer.
- **EFFECT-75.** A person can ask again for a request that is held or that
  failed. The host shows a button for this beside such a value, with no code in
  the pattern, and an author can bind the same action to a control. It sends
  `ask` for the subscription. For each request that the view reads and that is
  held, the server records the `ask` as a cause (EFFECT-67). For each one whose
  response is an error, it removes the response row and fires the demand rule,
  which is a case of the second transition of VIEW-63. The limits of EFFECT-29
  apply to both. An `ask` is a person's act where the session meets the
  conditions of EFFECT-65. It coalesces with others (EFFECT-26) and changes no
  field that a pattern stores.
- **EFFECT-76.** A request that a handler enqueued for an event of a session is
  not held, because the person is waiting and can act again. Its response is an
  error of kind `budget`, which the handler of the response receives. A request
  that a handler enqueued for any other event, such as one issued once
  (EFFECT-61) or by a schedule, is held until its deadline. After that its
  response is the same error.
- **EFFECT-77.** A reader of a value learns that its request is held and the
  time at which the next one can be sent. Whether a budget is used up reveals
  that requests were made, so budgets are kept apart by who may know of them:

  - The space's budget is charged only for requests whose label every reader of
    the space may read. Its state has that label.
  - A person's budget in a space is charged for requests that not every reader
    of the space may read. Its state is confidential to that person (LABEL-44).

  So a held request that every reader of the space may read reveals no private
  request.

  A request that some people of a space may read, and not all of them, is
  charged to one of them. The others may not learn the state of that budget.
  They are shown the last answer with no reason, or that the value is refused
  with no kind (VIEW-83). That a value they could read is now refused can still
  reveal something, which is a row of [Rulings
  needed](08-labels-and-policy.md#rulings-needed).

  The size of a response can depend on what the response holds. Where the
  label of a response admits fewer readers than the budget's state, the attempt
  is charged its whole reservation. The amounts
  used, by instance and call site, are rows of the space instance (SPACE-16).
  Owners read those of the space's budget, and each person reads their own.
- **EFFECT-78.** An owner of the space sets both amounts of the space's budget,
  and a person sets those of their own. Each does so by the verb `setBudget` of
  the space instance (SPACE-17). The server admits it only from a session of
  their own, as EFFECT-55 does for `cancel`: a session whose chain holds an
  `acts-for` link is refused, and so is an event that a handler sends. An agent
  or a pattern therefore cannot raise a budget. Neither amount can exceed the
  deployment's largest, which is $2.00 unless the operator states another,
  because the operator holds the credential and pays the service. The operator
  also states the prices, the defaults, and a limit for all spaces of the
  deployment together. A pattern can lower its own requests with `maxRequests`
  and can neither raise a budget nor read one. A new amount applies from the
  next reservation.
- **EFFECT-79.** The deployment's limit for one day is kept in the directory.
  Before a space reserves an attempt, the directory sets aside a part of the
  limit for that space and day, durably, and the space reserves only within
  what was set aside. A part is $0.10, or the reservation where that is larger.
  The limit therefore holds though spaces reserve independently, and what a
  space does not use of a part is not available to others that day. A request
  it stops is held as one that the space's budget stops, and the operator is
  told. It reveals to a reader of one space that the deployment was used
  elsewhere, which is in the same row of [Rulings
  needed](08-labels-and-policy.md#rulings-needed).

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
  `writer` or higher, up to the size the deployment allows for one file
  and the bytes it allows one principal to hold with no row. It refuses
  an upload over the size before it stores the bytes. The blob connector
  stores the bytes once under their hash, and the server returns a
  _receipt_: a keyed token (CLIENT-64) over the space, the principal,
  the hash, the media type, the size, and a time at which it lapses. The
  response is the same in bytes and in what it does whether or not the
  store already held those bytes.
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
  the reference it holds, whole or as a range. For a value the principal
  may not read, a value that holds no reference, and bytes the store no
  longer has, it returns the refusal of DATA-61 in equal bytes. No
  request names a hash, and no location holds a token. The response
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
  fetch is refused (EFFECT-59).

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
| A stream's clearance is checked when a viewer subscribes and never again | EFFECT-33 | T-EFFECT-10 | C-166 |
| Streaming is specified against a model of a stream, with no connector, no network, and no frame | T-EFFECT-10, T-EFFECT-17 | T-EFFECT-10 | C-166 |
| The timing of a request reveals data that does not flow to its sink | EFFECT-17, LABEL-55 | T-EFFECT-8 | A-115 |
| A sink's ceiling per viewer is interned with data classes, and classes multiply with every set of viewers | EFFECT-2, LABEL-8 | T-LABEL-15 | A-019 |
| A value with no parsable destination is admitted to a sink | EFFECT-5 | T-EFFECT-1 | C-161 |
| A response from outside is used with no check of its type | EFFECT-4 | T-EFFECT-14 | B-002 |
| A sink response, a row per message, or a commit per token is stored as derived state | EFFECT-31, EFFECT-32 | T-EFFECT-10 | A-034 |
| Two rows share one pending request, one of them moves to another digest, and the request the other still needs is canceled and never issued again | EFFECT-25 | T-EFFECT-5 | D-009 |
| A request issued on demand or on a freshness interval never fires, because nothing was written and a rule fires only on written rows | VIEW-63 | T-EFFECT-5, T-EFFECT-16 | D-025 |
| An open page sends paid requests all day with nobody acting, and only a limit per second applies | EFFECT-65 to EFFECT-67, EFFECT-72 | "The cause of a request", "The day's budget" | |
| A person asks a question, and the request counts as automatic because a derived value sent it | EFFECT-67 | "The cause of a request" | |
| A restart or a restored backup sets the day's amount back to zero | EFFECT-71 | "The day's budget" | |
| One person's private requests stop a request that others see, and so reveal themselves | EFFECT-77 | "Budgets and private requests" | |
| Spaces that reserve at the same moment together exceed the limit of the deployment | EFFECT-79 | "The deployment's limit" | |

## Tests

External connectors in these tests run as processes on sockets and record
what they receive. The harness connector runs inside the server (EFFECT-55).

- **T-EFFECT-1. Ceilings.** A request above its sink's ceiling refuses its
  event. A request that was within the ceiling at commit, and is above it
  after a label tightens before dispatch, is not sent. A request whose
  destination cannot be parsed is not sent. The connector records nothing in
  each case.
- **T-EFFECT-2. Crash at each step.** The server is killed after each of the
  six steps of EFFECT-11, and a new process is started over the same
  database. A sink that honors idempotency keys records one logical request.
  A sink that does not is sent nothing more, the request is fenced, and its
  response is `unknown`.
- **T-EFFECT-3. A failing connector.** A connector that throws, one that
  times out, and one that closes its socket: each attempt has a recorded
  outcome, retries follow the sink's policy, and no request is left without a
  state in the database.
- **T-EFFECT-4. Authority at dispatch.** Between commit and dispatch: a
  grant is revoked, the principal loses its role, the request is canceled,
  and the request expires. In each of the four cases nothing is sent and the
  response is an error.
- **T-EFFECT-5. Demand.** With no consumer, zero requests. A consumer
  appears: one request. A second consumer of the same label class: still
  one. A consumer of another label class: a second request. The consumer
  leaves before an attempt is reserved: the request is canceled. The view is
  opened again after the response: zero requests. Two rows at one call site
  ask for the same digest, and one changes to another digest before an
  attempt is reserved: the request is not canceled. A row changes from one
  digest to another and back before an attempt is reserved: one request is
  pending for the first digest at the end.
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
  requests from one rule firing and one commit, and creates no instance.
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
  confirmed by a person's gesture commits with that person's integrity.
- **T-EFFECT-12. An agent's bounds.** An agent whose model always returns a
  tool call stops at its step budget. `stop` ends it between steps. Other
  events to the space commit between its steps.
- **T-EFFECT-13. A tool that reads.** After a tool reads a row whose label
  does not flow to the model's sink, the next request to the model is
  refused, and the dialog shows the refusal.
- **T-EFFECT-14. Decoding.** A response that does not match the declared
  type yields a response of kind `error` and no value of that type. A header
  that the request and the binding list arrives, with the values of a repeated
  one joined. One that the request does not list and `Set-Cookie` do not. A
  request for a header that the binding does not list is not sent.
- **T-EFFECT-15. Once.** A generated image: the view is closed and reopened
  during generation, the event that started it is delivered again, and the
  server restarts. The connector records one generation, and the row holds a
  reference and no bytes.
- **T-EFFECT-16. Freshness and limits.** With a declared interval, a bucket
  change with a consumer issues one request, and without a consumer issues
  none. A call site over its limit issues nothing, reads as an error of kind
  `budget` that states a time, and issues its request at that time with no write
  and no message from a client.
- **T-EFFECT-21. An agent run from a derived value.** A pattern calls `agent`
  for each task, and a harness for tests follows the requests. Ana adds a task
  with no view open: one request row is written with Ana as its requester. A
  harness that holds Ana's chain claims it, and one that holds only Ben's does
  not. The run's result is the call's value for every reader who may read it.
  The task's text, which Ana authored, is a direct command, and a changing
  call the run makes on it commits with Ana as the acting principal and the
  harness's key as the delegate. With the same words composed into one string
  with other text, the run's changing call is refused and its result is still
  written. Ben marks Ana's task ready: the run is Ben's, Ana's text is context
  to it, and it changes nothing. Editing the text starts no second run, and
  changing the key starts one. With no harness holding the requester's chain,
  the call reads as pending, and a harness that is given the chain later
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
  never opens it, has none. Dee, who has no grant to send to the harness,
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
  refused. An upload by a `reader` is refused, and one over the size
  bound is refused before its bytes are stored. Two principals upload
  the same bytes: each response equals in bytes the response for bytes
  the store did not hold, and the store holds one copy. After the row is
  removed and the retention time has passed, the bytes are gone and a
  fetch is refused, and bytes that no row ever held are gone after their
  receipt lapses. A write of the reference into a row of another space
  is refused at commit. The server has no route that takes a hash. After
  the member's role is revoked, its fetch is refused in equal bytes with
  a fetch for a row that never existed.

- **T-EFFECT-18. Home decisions.** An agent acting for the owner with
  permission to propose subscribes and submits proposals. It cannot decide
  them. An unsigned owner decision fails. Signed approval, rejection and
  expiration by ID each reach the agent's open subscription.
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

### Tests of the proposed budgets

These tests check EFFECT-65 to EFFECT-79, which are proposed as D55. They get
numbers in [the catalog](14-verification.md#catalog) when the owner accepts the
design.

- **The cause of a request.** A page derives a composed prompt from a stored
  question, with a freshness interval. The connector's record and the cause
  stored with each request are read after each case. A person's event stores a
  question: a person's. The interval ends: automatic. The person opens the page
  after a later interval ended: a person's. The connection drops, an interval
  ends, and the client subscribes again: automatic. A person's event asks for a
  summary of imported rows, and another removes one of the rows: each a
  person's. An agent that acts for the person stores the same question:
  automatic. A guest frame sends its event on a timer: automatic. The person
  scrolls to a row whose request was never sent, and types in a text field that
  commits by `seal`: each a person's. In one batch another person's event
  writes a row that the prompt does not read, and the interval has ended:
  automatic. The same batch with a write to the question: a person's. A
  person's request is held, the server restarts, and the end of the day sends
  it: a person's.
- **Sequences.** One person's event starts requests that each follow from the
  response of the one before. The first 16 requests are the person's, the next
  are automatic, and requests end when the automatic share is used up. An event
  that a handler sends to another space on this server keeps its cause there,
  and one from another server is automatic.
- **Prices.** The connector's service reports known counts. The cost is the sum
  of each count times its price, rounded up, with a prompt on each side of a
  length at which the price changes. A binding with a model that has no price
  stops with an error that names the model, and so does one with a counter that
  has no bound. While the connector counts the tokens of a payload, the service
  receives nothing. A response with no usage, one that names a model with no
  price, and an attempt of unknown outcome are each charged the reservation. A
  connection that is refused before anything is sent is charged nothing.
- **The day's budget.** Automatic requests stop at the automatic share, and a
  person's request is still sent. Requests of a person stop at the total. Two
  requests that the rest covers only singly are enqueued together: one is sent.
  The server is killed after the reservation and after the egress record, and
  the space is restored from a backup made before both: the amount used is the
  same each time. At the end of the day in UTC, held requests are sent, a
  person's first. A response that arrives after midnight changes the amount of
  the day before. A generation from a derived value, one that a handler
  enqueued, a dialog's turn, and an embedding are charged to one amount. A list
  of five rows has a budget for three: the first three in the order of the list
  are sent and two are held. One held row is deleted, and its request is never
  sent. The amount is raised, and the other is sent.
- **Requests from handlers.** With the budget used up, a person's event
  enqueues a generation, and its response is an error of kind `budget` at once.
  A schedule's event and an event issued once enqueue the same: each is held,
  is sent on the next day where its deadline allows, and has the error at its
  deadline otherwise. The marker of the event issued once is unchanged and no
  second event is sent. A dialog's turn ends with the error and shows it.
- **Who pays.** One request is made for each case of EFFECT-53, and the amount
  of the payer it names changes. A request in a private group that no one
  watches is charged to the person whose event caused it. A person whose role
  was revoked is passed over. A request with no payer is not sent and reads as
  an error.
- **The last answer.** An interval ends while the budget is used up: the value
  is the last answer, with the time it arrived and the reason. The same holds
  while the new request is pending and after it failed. The question changes:
  the last answer is not shown. The host's button is shown beside the value.
  `ask` from a person sends the held request while the total covers it, and
  sends a failed one again. `ask` from an agent does not count as a person's.
- **Budgets and private requests.** No limit of the deployment is reached. Two
  states differ in the requests that Ana made and only Ana may read, up to the
  whole of her budget, and in the size of their responses. Ben's results, held
  requests, times, and frames are identical in both, and so are the rows that
  an owner reads of the space's budget. A request that only Ana and Ben may
  read is charged to Ana and is held: Ana is shown the kind `budget` and the
  time, and Ben is shown neither.
- **Who sets a budget.** An owner changes the space's amounts and a person
  their own. A writer, an agent that acts for the owner, a handler, and the
  person who installed the pattern are refused the space's. An agent that acts
  for the person is refused the person's. An amount above the deployment's
  largest is refused. An amount below what was used stops the next request.
- **The cost of a run.** The harness's budget for a requester covers part of a
  run: the run ends at that part. With the budget used up, no request of that
  requester is claimed until the next day, and its call reads as pending. An
  automatic request stops at the automatic share, and a person's request is
  still claimed. A request that waits, and one that is canceled before a claim,
  change no amount.
- **The deployment's limit.** Requests of many spaces are enqueued together
  against a limit that covers a part of them: the sum of what is reserved never
  exceeds the limit. The server is killed after the directory set a part aside
  and before the space reserved, and the sum still does not exceed it.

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
  rules, coalescing, and the limits of a rule.
- [Labels and policy](08-labels-and-policy.md) checks ceilings, labels
  responses, and decides what a model's output may write.
- [Client and rendering](09-client-and-rendering.md) carries `stream`
  messages to holes and hosts confirmations.
- [Server host](11-server-host.md) runs the dispatcher, holds credentials,
  and relays streams.
- [Spaces and membership](21-spaces-and-membership.md) defines the space
  instance, which shows the budgets and has the verbs that set them.
- [The agent harness](26-agent-harness.md) keeps the budget for the runs it
  makes and ends a run at its limit on cost.
- [Search](15-search.md) requests embeddings as derived values, and its
  vector index is a consumer of each row's request.

## Rulings needed

This module states no rule of its own. It depends on these rows of [Rulings
needed](08-labels-and-policy.md#rulings-needed), each of which the owner has
ruled: a request issued by a derived value, a rule's event carrying its
trigger's label, and writes through a reference with the supplier's integrity
counted. What a used-up limit on cost reveals (EFFECT-77, EFFECT-79) is a row
there that is open.

## Open questions

- **The design of budgets.** EFFECT-65 to EFFECT-79 are proposed as D55. The
  owner has named $2 a day as the starting amount. What it applies to, the
  automatic share, who pays, who may raise an amount, and what limits agent
  runs are questions Q29 to Q33 of [the decision
  register](decisions.md#open-owner-questions).
- **The deployment's limit** of EFFECT-79 has no default. Without one, the
  deployment's cost for a day is bounded only by the number of spaces and people
  times the largest amount.
- **One person who uses up a space's budget** leaves nothing for the others that
  day. Whether each person has a part of the space's budget is not decided.
- **A person's act on another server** counts as automatic in this space
  (EFFECT-67). The person's signed event could be sent along as evidence, and no
  message carries it.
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
  is permitted only for a sink whose binding allows it (EFFECT-21). The
  default is that a binding states two things, both off unless set: that
  requests triggered by demand may be sent, and that a request made for
  one viewer may be sent. What more a binding has to state is looked at
  again once connectors exist.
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
- **Binding a sink.** EFFECT-1 makes the binding a row. What a person sees
  when a pattern asks for a sink the space has not bound is a product
  decision.
