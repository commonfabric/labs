# Invocation and outcomes

Module 20 of [the runtime](README.md). It specifies what any
authenticated client can rely on when it sends an event to a verb: what the
event carries, the states it passes through, what its outcome holds, which
parts of the outcome the sender is shown, how an outcome is found again
after a lost response, and how a commit relates to an effect the commit
asked for. Review it with knowledge of the command line, the agent harness,
and any service that calls verbs without a screen.

## Scope

[Pattern language](02-pattern-language.md#handlers) says what a handler is.
[Store and commit](06-store-and-commit.md#events) admits an event, runs it in a
batch, and records its outcome. [Client and
rendering](09-client-and-rendering.md#the-protocol) defines the `event` message
and what a browser does with each outcome. [Labels and
policy](08-labels-and-policy.md#observations) decides what an observation's
label is. This module adds no second way to call a verb. It states the one
contract those modules imply, for a caller that may be a browser, the `cf`
command, the file-system mount, an agent, a background service, or a tool that
sets up a space, and it closes what they leave open: the parts of an outcome, a
success the sender may not observe, and retrieval.

## Design

### One invocation

- **CALL-1.** Every client calls a verb with the `event` message of [Client and
  rendering](09-client-and-rendering.md#the-protocol), and with no other
  message. A client with no core, which [Connection and
  compatibility](17-connection-and-compatibility.md#kinds-of-client) calls a
  _row client_, sends the same message as a browser and leaves out the two parts
  only a predicting client has: the client event identifiers the event depends
  on, and session-scope values. The server runs both the same way.
- **CALL-2.** An invocation carries these parts and no others:

  | Part | Set by | Meaning |
  | --- | --- | --- |
  | Client event identifier | The client | The retry key of STORE-15. At least 16 bytes that the client chose so that no other action of its principal on the same target has them. |
  | Target | The client | An instance and a handler, which is an exported verb or a bound handler ([CORE-108](04-core-execution.md)), and the owning row where the handler belongs to a sub-pattern applied per row (STORE-14). The handler is named by its permanent identifier (PLAN-8). An address designates an exported verb and no bound handler, so a client that holds no template calls exported verbs. |
  | Arguments | The client | One value of the verb's event type (PLAN-51), in the encoding of the `abi` crate |
  | Created time | The client | Used as STORE-17 says and for nothing else |
| Plan | The client | The hash of the plan the client formed the event against. Used to decide `plan-changed` (CALL-8) and for nothing else |
  | Dependencies, session-scope values | A predicting client | As CLIENT-44 and CLIENT-53 define |
  | Optional ordering predecessor (`after_burst_id`) | A client recovering a rotated micro-frame burst standalone | Names an earlier rotated burst on the same `(principal, target)` that must settle first without `CLIENT-47` cancellation if refused (STORE-89, CLIENT-116) |
  | Optional sealed burst | A client sealing or replaying a micro-frame burst ahead of a second invocation | Either `LiveBurst(burst_slot, burst_id, after_burst_id, plan_hash, burst_created_at_ms, to_seq, chain_head)` on the burst's session or `ReplayBurst(burst_id, after_burst_id, target_burst, plan_hash, burst_created_at_ms, coalesced_argument)` when piggybacking recovery ahead of a distinct second invocation (CLIENT-115, CLIENT-116; standalone recovery of a burst alone sends an ordinary single `event` with `client_event_id = burst_id`, optional ordering `after_burst_id`, and `sealed_burst = None`, and space-instance verbs of SPACE-25 disallow `sealed_burst` and are `rejected` as `invalid`). Admitted or deferred with the invocation as an atomic two-event pair against SERVER-22's batch caps (returning `busy` if `after_burst_id` is unsettled, or `rejected` with class `budget` and bound `batch-pair` of CALL-29 without consuming either key if an empty batch cannot fit both); once admitted, the burst runs first under `retry_key = burst_id` and the invocation runs second in the same batch under `client_event_id` |
  | Key slot, event sequence, and signature | The client or the shell | The session's key-indexed ML-DSA-65 interaction signature over `session_anchor` and `event_seq` (CLIENT-112), or signed gesture evidence where the action is trusted (CLIENT-65, SPACE-25) |
  | Request identifier | The client | Carried to the outcome and the deltas for tracing (SERVER-10). It identifies nothing durable. |

- **CALL-3.** Nothing in an invocation sets the context a handler sees
  (LANG-33). The acting principal is the session's (SERVER-14), the time is
  the server's (SERVER-16), and every identifier of a row the handler
  creates is minted by the server (DATA-17). A caller that needs the
  identifier of a row its event creates reads it from the outcome
  (CALL-12).
- **CALL-4.** A position of the event type that is a reference is filled
  with an identifier the session holds (CLIENT-18) or with an address
  ([Addresses](18-addresses.md)), which the server resolves for the session
  as part of admission. The encoding marks which of the two it is. A string
  in a position typed as data stays a string, whatever it looks like
  (DATA-60).
- **CALL-5.** The verb's event type, result type, declared effects, and the
  requirements a caller has to meet are read from the plan's interface
  ([Interface and reads](19-interface-and-reads.md#describing)). A client
  needs nothing else to form an invocation.

### The states of an event

An event is in one of these states on the server. The state decides what a
second sending of the same principal, target, and client event identifier
gets.

| State | Entered when | Recorded durably | A second sending gets |
| --- | --- | --- | --- |
| Not known | No record exists | No | It is a new action (STORE-16) |
| Admitted | The event passed the checks of CALL-6 and has an ingress identifier (SERVER-20) | No | It waits for the same outcome. The handler is not queued twice. |
| Run | Its batch ran and has not synced | No | As for admitted. Nothing is released (XSPACE-12). |
| Settled | Its batch is durable and holds its outcome (STORE-19) | Yes | The recorded outcome, filtered as CALL-17 says. The handler does not run. |
| Trimmed | Retention removed the record (STORE-64) | No | The response `rejected`, with the reason `expired` (STORE-17) |

A crash moves an admitted or a run event back to "not known", because
nothing of it was durable (STORE-20). An event that made a call into another
space stays admitted, because the call is durable (CALL-8). A settled event stays settled through
a restart and through a restore that the restore journal covers
(SERVER-49).

- **CALL-6.** Admission checks an event before it gets an ingress
  identifier: the arguments decode against the verb's event type, the target
  and every reference resolve for the session, the caller's role admits the
  verb ([SPACE-14](21-spaces-and-membership.md#members-and-roles),
  [SHARE-14](23-sharing-and-invitations.md)), the created time is inside the
  retry window and no later than the server's clock by more than a bound the
  deployment's configuration states, each dependency names an event the
  server knows, and the space's queue and the principal's bound have room.
  An event that fails a check is not admitted. It gets a _response_ and no
  outcome, and nothing about it is recorded.
- **CALL-7.** There are two responses that are not outcomes. `busy` says
  when to send again (SERVER-21, SERVER-23, SERVER-24). `rejected` carries
  one reason of the table in CALL-14 and says that this message will be
  rejected again unless something it names changes. After either, the client
  event identifier is unused, and a query for it (CALL-18) finds no record.
- **CALL-8.** Every admitted event settles, and settles once. Its outcome is
  one of four: committed, refused, `fault`, or `plan-changed`, with the
  meanings of [the outcome table](09-client-and-rendering.md#the-protocol).
  A press that calls verbs in other spaces settles when all its calls have
  answers (XSPACE-67). It stays admitted through a crash because the calling
  space saves the calls with its own writes. A second sending waits for the
  same outcome, also after an
  upgrade of the calling pattern. A refusal by the other space, `not-found`
  included, is a recorded outcome of the event.
  Calls within one space commit with the event. A verb called on an instance
  that the event creates reads its initial inputs and the changes of earlier
  calls. A failure of a local call leaves the instance and the event's other
  writes uncommitted. So each change of the event, and each call into another
  space, is checked against what all of its handlers in this space read
  (LABEL-132).
  An outcome never changes after it is recorded. A verb's _argument
  contract_ is its event type and the requirements a caller has to meet
  (PLAN-51). Where the plan an event states (CALL-2) is not the plan its
  target's lineage runs, the server compares the verb's argument contract in
  the two plans. It matches the arguments by name (XSPACE-38). Where the verb
  is still exported under its permanent identifier, the matched arguments have
  equal types and requirements, and every other argument of the later plan is
  optional, the event runs under the plan the lineage runs. Each value goes to
  the argument of the same name. Otherwise, or where the server no longer holds
  the stated plan, the outcome is `plan-changed`. A difference of the hash alone
  refuses nothing. An event that names a bound handler is compared by the
  verb that handler exports in the stated plan, and it runs that handler or
  none. Where the plan the lineage runs exports the verb through another
  handler, the outcome is `plan-changed`: a person who pressed one button
  never gets another button's action. An event that settled before the plan
  changed is still a redelivery, because its target is the handler the
  client named (STORE-15).
- **CALL-9.** The server sends an outcome only after it is durable
  (SERVER-11), in a `frame`. A session with no subscription receives the
  frame as any session does. No client learns an outcome by waiting for a
  delta (VIEW-50).

A client holds an event in one of these states:

| State | Meaning | What the client does next |
| --- | --- | --- |
| Sent | The message left and no response has arrived | Waits |
| Waiting | The last response was `busy`. The event may have committed, if its space failed during the turn ([SERVER-65](11-server-host.md#faults)) | Sends the same message after the stated time (CLIENT-24) |
| Uncertain | The connection ended while the event was sent or waiting | For an ordinary event, checks `outcome` (CALL-18) first whenever needed to exclude an unjournaled restore gap (such as on a sender-only session with no `first` or when `sent_generation` is unknown), moves to `Unknowable` if a gap cannot be excluded, and otherwise re-signs under the new session's anchor and sends again; for a reviewed action, always queries `outcome` first without re-signing gesture evidence (CLIENT-112): applies if `Settled` (including after a `SERVER-49` restore), waits if `Admitted`, prompts for a fresh gesture only if `NotRecorded` proves non-execution (`created_at_ms >= trimmed_before_ms` and no unjournaled restore gap since `sent_generation`, CALL-18), and moves to `Unknowable` otherwise |
| Settled | An outcome arrived | Acts on it, and may forget the event |
| Rejected | The response was `rejected` | Reports the reason. A corrected action is a new event with a new identifier. |
| Unknowable | The event is uncertain and the retry window has passed | Reports that it cannot tell whether the action took effect, and reads the state the action would have changed |

- **CALL-10.** A client that may need to find an outcome or resend (whether
  on the same session after a `busy` or `expired-burst` response or after a
  reconnect or process restart) retains the complete logical invocation of
  CALL-2 until durable settlement, or until its person gives it up:
  `client_event_id`, `target`,
  `created_at_ms`, `sent_generation: Option<u64>` (the space generation
  last observed on `first`, `frame`, `described`, or `settled` before
  sending, or `None` if none was observed), `plan` hash, `arguments`, any
  predicting-client `dependencies` and `session-scope values`, and for any
  unsettled burst its logical `(burst_id, after_burst_id, target_burst,
  plan_hash, burst_created_at_ms, sent_generation, coalesced_argument)` (or
  reconstructible steps, kept
  even on the same session because a signed `seal` or `LiveBurst` carries
  only the chain head digest $H_{\text{to\_seq}}$ and not
  `coalesced_argument`, together with any locally held deletion targeting an
  unconfirmed provisional `(span_token, coord_start, len)` slice until that
  target burst settles or reverts, CLIENT-114; an ordinary event may also
  cache its signed message bytes for same-session `busy` redelivery). On a
  new session, before replaying an uncertain ordinary event, a client that
  has not already received a `first` on the new session proving no
  `journal_gap_gen` occurred after `sent_generation` (for example, a
  sender-only caller with no subscription or one whose `sent_generation` is
  `None`) queries `outcome` (CALL-18) first: applying `Settled`, waiting on
  `Admitted`, moving to `Unknowable` without replaying when `NotRecorded`
  falls before `trimmed_before_ms` or cannot exclude a gap (`journal_gap_gen`
  is set and `sent_generation` is `None` or `< journal_gap_gen`, CONN-16),
  and otherwise regenerating `session_slot`, `event_seq`, any `ReplayBurst`
  encoding (or standalone recovery `event` with `client_event_id = burst_id`
  and `sealed_burst = None`), and the signature over the new `session_anchor`
  while keeping every logical field unchanged; for an uncertain reviewed
  action (and any burst piggybacked on one), the client always queries
  `outcome` first for each key (CALL-18, CLIENT-112, CLIENT-116): applying
  `Settled` (including a journaled outcome restored by `SERVER-49`), waiting
  until settled when `Admitted`, moving that key to `Unknowable` without
  replaying or re-prompting when `NotRecorded` reports `created_at_ms <
  trimmed_before_ms` or cannot exclude a restore gap (`journal_gap_gen` is
  set and `sent_generation` is `None` or `< journal_gap_gen`, CALL-18), and
  when `NotRecorded` proves no live commit, monotone-plane change, or effect
  reservation exists in `generation` (`created_at_ms >= trimmed_before_ms`
  and either `journal_gap_gen == None` or `sent_generation >=
  journal_gap_gen`), replaying an unrecorded `burst_id` as a standalone
  single `event` first and presenting an unrecorded reviewed action on the
  refreshed confirmed surface for a fresh gesture rather than re-signing old
  evidence. A client that sends an
  action again under a new identifier has asked for the action twice
  (STORE-16), and no rule of the server protects it from that.

### What an outcome holds

```rust
struct Outcome {
    event: ClientEventId,
    request: RequestId,
    generation: u64,
    disposition: Disposition,
}

enum Disposition {
    Committed {
        positions: Positions,          // as STORE-45 allows this caller
        result: Shown<Value>,          // of the verb's result type
        minted: Vec<Minted>,           // site, ordinal, identifier
    },
    Refused { reason: Reason },
    Fault,
    PlanChanged,
    Undisclosed,
}

enum Shown<T> { Value(T), Withheld }
```

- **CALL-11.** A committed outcome carries the handler's result as a value
  of the verb's result type. A verb whose handler returns nothing has the
  result type `Unit`. A result type that includes `undefined` is `Optional`,
  and the result is then the value itself, or `Unit` if there is none.
- **CALL-12.** A committed outcome lists the rows the event created, each
  with its allocation site, its ordinal at that site, and the identifier
  the server minted (CLIENT-46). The identifiers enter the set the session
  may name (CLIENT-18). A verb that is meant to hand its caller a row it
  created returns the row as its result, so a row client needs no
  knowledge of sites.
- **CALL-13.** An outcome names no ingress identifier and no batch number.
  Both count events of other principals (STORE-44). The positions it names
  are the ones STORE-45 and LABEL-81 let this caller see.
- **CALL-14.** A refusal and a `rejected` response each carry a _reason_:
  one class from a closed list, and a detail where the class has one and
  the caller may be shown it. The classes are static identifiers.

  | Class | Stated when | Detail | Response or outcome |
  | --- | --- | --- | --- |
  | `invalid` | The arguments do not decode against the event type, a `micro` or `seal` names a branch (LIFE-70), or a space-instance verb carries `sealed_burst` (SPACE-25) | The position in the event type | `rejected` |
  | `not-found` | The target or a reference names nothing this session may name: a missing row, a removed one and one the principal may not read are the same (DATA-61). A session that may not read the space also gets it for every verb that it may not send | None | `rejected` |
  | `expired` | The created time is outside the retry window (STORE-17), or further ahead of the server's clock than CALL-6 allows | The window | `rejected` |
  | `expired-burst` | A standalone `seal` or an `event` carrying `LiveBurst` names a burst whose seal deadline passed or whose live slot is no longer open on this session, leaving `burst_id` and `client_event_id` unconsumed for recovery (CLIENT-116) | The `burst_id` | `rejected` |
  | `dependency` | An event this one depends on was refused, or is not known (CLIENT-47). Or the event names an earlier one, and the server does not have what that one left in the tab. The page then sends the event again with the values (CLIENT-53) | The identifier of that event, in the first case | Refused, and `rejected` without a recorded outcome in the second case |
  | `handler` | The handler refused with `throw` (LANG-40) or a computation failed | The handler's text, if any. If another instance failed to compute a member, the message names the member (VIEW-84) | Refused |
  | `label` | The kernel refused a read, a flow or a declared writer | The record of LABEL-88 | Refused |
  | `guard` | A guard on a row version failed (STORE-22), or a home already records the delegation (IDENT-19) | The row, where a guard on it failed | Refused, and `rejected` for a delegation |
  | `evidence` | A value lacks the integrity its reader or writer requires (LABEL-93), a trusted action's evidence is absent or does not verify (CLIENT-66), or the event names a predicted row that the server's run did not create in the predicted place (CLIENT-46) | Which covered field, for a trusted action | Refused |
  | `stale-render` | A reviewed action names a delivery that the server replaced by a later one more than `render_validity_ms` ago, or one that the session did not receive, so the shell must refresh and ask for a fresh gesture (CLIENT-68). A signed space act is more than one day old (SPACE-25) | None | Refused |
  | `budget` | The handler used its fuel, the event passed the hop bound (SERVER-27), a run or its commit reached another bound of the server, or the message (or `sealed_burst` pair) is larger than one event or one batch may be | The bound and its value (CALL-29) | Refused, and `rejected` for a message or pair rejected before admission |
  | `unavailable` | The commit relied on state of another space or server that could not be confirmed in time (XSPACE-34), or the server cannot run the plan of the target, of the instance to create or of the instance that made a call (LIFE-98) | None | Refused, and `rejected` for an event to an instance whose plan cannot run |
  | `role` | The act needs a role that the person does not have, and the session may read the space | The role | `rejected`, and Refused for a verb of the space instance or a role lost before the commit |
  | `session` | The session or a delegation that it uses ended, or the access that the session was given does not cover the act (IDENT-20) | `ended` or `scope` | `rejected`, and Refused if the session ended after the admission |
  | `unsupported` | No rule forbids the act, and the runtime cannot do it yet | An entry of the list below | `rejected` or Refused |

  A detail is an observation and is delivered as CALL-15 says. The details
  of `role`, `session` and `unsupported` follow from the plan, the session
  and the server's build, so they are delivered without a label. A client
  shows a class it does not know as a refusal with no detail, and `session`
  or `unsupported` with an entry it does not know as that class. The log keeps
  the refusal class and its case. An event that is sent again gets that
  verdict, even if the session's role has changed. A stored `policy` reads as
  `label`.

  | Entry of `unsupported` | What the runtime cannot do yet |
  | --- | --- |
  | `branch` | Record this change in a rehearsal branch, or carry it out in a merge |
  | `call` | Call another instance in the same space from a response handler, or make a call between spaces that XSPACE-70 excludes |
  | `argument` | Send an argument that XSPACE-70 excludes, such as a row reference or a file |
  | `tab-value` | Use a value of a tab in an event that no page of the instance sent |
  | `file` | Store a file that belongs to another space |
  | `linked` | Change a field or a collection that belongs to another instance, or link an input to a field in the user or the session scope (DATA-23) |
  | `instance` | Create an instance from a rule or a response |
  | `tables` | Create an instance whose plan has a field that the space's table lacks or stores with another type (LIFE-15), or write a row that does not fit its table (STORE-23) |
  | `service` | Send a request to a service that the server does not offer |
  | `agent-queue` | Send this event to the queue of agent requests |
  | `proposal` | Send this event to the pattern for proposals |
- **CALL-29.** A bound of the server that an event reaches refuses that
  event and nothing else. The detail of a `budget` reason names the bound
  from a closed list and states its value, so that a caller can send a
  smaller event. A client shows a bound it does not know as `budget` with
  no detail. No row the event wrote remains, and the space answers the
  next request. Which bound a run reached depends on what the run read, so
  the detail is delivered as CALL-15 says, and a caller who may not learn
  whether the event committed is shown `Undisclosed`.

  | Bound | Reached when |
  | --- | --- |
  | `event-bytes` | The arguments and evidence of one event are larger than the log holds for an event, or its session-scope values are larger than the server takes (CLIENT-53), or the limits that it states (CLIENT-140) take more than 1 MiB when each value has its own copy. The event is `rejected`, because it cannot be recorded whole |
  | `fuel` | A handler or a read used its fuel |
  | `commit-pages` | The commit of one event would change more pages of the store than one commit may. The commit is undone whole and the event is recorded as refused |
  | `elements` | An array value would hold more elements than a value may |
  | `value-bytes` | The values of one run would hold more bytes than a run may |
  | `rows` | A read or a handler would load more rows of a relation than may be loaded without an index |
  | `hops` | The hop count of an event produced by a rule or by another space exceeds the hop bound (SERVER-27) |
  | `call-depth` | A run's calls would nest deeper than a run's calls may ([CORE-73](04-core-execution.md#fuel)) |
  | `value-depth` | A value's records and arrays would nest deeper than a value's may (CORE-72) |
  | `daily-calls` | The space has sent its number of paid requests for the day (EFFECT-87) |
  | `delegation-lifetime-ms` | The delegation exceeds this kind's maximum lifetime in milliseconds (IDENT-8). The reply names the cap. The log keeps only the class `budget` for this limit |
  | `unsealed-chain` | A session's unsealed `micro` chain would exceed `max_unsealed_frames` or `max_unsealed_bytes` ([CLIENT-115](09-client-and-rendering.md)) before a seal arrives |
  | `batch-pair` | An `event` carrying a `sealed_burst` attachment and its burst together exceed what one empty batch of SERVER-22 admits ([CLIENT-115](09-client-and-rendering.md)). The message is `rejected` before admission without consuming either retry key so the caller seals the burst separately first |
- **CALL-30.** Each bound of CALL-29 is a constant of the deployment, and
  `welcome` states the two a client sizes an event by, the largest event
  and the largest value
  ([CONN-9](17-connection-and-compatibility.md#opening-a-session)), so a
  client does not learn them by being refused. The bounds are set
  together. An event that `event-bytes` admits, and whose handler stores
  what it was sent, is not refused for `fuel`, for `value-bytes`, or for
  `commit-pages` on account of the size of its arguments
  ([CORE-111](04-core-execution.md#fuel),
  [STORE-83](06-store-and-commit.md#the-sequencer)). The values hold the
  large-store targets
  ([Targets and measurement](01-targets-and-measurement.md)): one event
  carries at least 8 MiB, and one value at least 1 MiB.

### What the sender is shown

Each part of an outcome is an observation, and
[Labels and policy](08-labels-and-policy.md#observations) gives each its
label. This module states which parts there are, so that a part the sender
may read is not withheld because another part is confidential.

- **CALL-15.** The server checks three parts of an outcome for delivery to
  the sender, each under its own label: the disposition, which carries the
  branch label of the run at its end (LABEL-30) and the label of whatever a
  commit check that refused depended on (LABEL-88); the result or the
  detail of the reason, which carries its value's label as well; and each
  entry of the minted list, which carries the existence label of its row.
  A minted entry the sender may not read is left out, and the list does
  not say how many were left out.
- **CALL-16.** Where the sender may not read the disposition's label, the
  outcome it receives is `Undisclosed`: the uniform refusal of LABEL-33.
  Its bytes are the same whether the event committed, was refused, or
  faulted. It says that the event is settled and will not run again under
  its identifier, and it says nothing about whether the event took effect.
  A client does not present `Undisclosed` as a failure. It tells the
  person or the calling program that the action was received and that its
  result is not available to them.
- **CALL-17.** Where the sender may read the disposition and not the
  result, the outcome is committed with the result `Withheld`. The
  positions and the minted entries the sender may read are still present.
  Rows the event wrote reach the sender's subscriptions through the
  delivery check of each delta, apart from the outcome.
- **CALL-19.** A handler that must tell every caller that its action was
  taken does not branch on data its callers may not read before it
  returns. A check for an action already taken is made by the retry key,
  which runs no handler (STORE-15), and not by a lookup of what the space
  holds. The static flow check reports a verb whose disposition its
  declared callers could not read
  ([PLAN-79](03-compiler-and-plan.md#static-flow-checking)).

### Finding an outcome again

- **CALL-18.** A client finds the outcome of an event it sent in two ways.
  It sends the same `event` message again, which is a redelivery
  (STORE-15): the handler does not run, and the response is the recorded
  outcome, or the event runs now if the server never admitted it. Or it
  sends an `outcome` message with the space, the target, and the client
  event identifier, which runs nothing. The `settled` message that
  responds says one of three things: the event is settled, with its
  outcome; the event is admitted and has no outcome yet; or the server
  holds no record, with the current `generation`, any `journal_gap_gen`
  recorded by an operator restore without a complete journal
  ([SERVER-49](11-server-host.md)), and the created time before which
  records have been trimmed. Because `SERVER-48` and `SERVER-49` restore the
  retry record and settled outcome of every committed event that changed the
  monotone plane or reserved an effect attempt (and preserve the monotonic
  `journal_gap_gen` in the directory across later restores), an event created
  at or after `trimmed_before_ms` and reported as not recorded when
  `journal_gap_gen` is unset—or when the client's retained `sent_generation`
  is known and `sent_generation >= journal_gap_gen`—holds no surviving row
  write, monotone-plane change, or effect reservation in `generation` (it
  never took effect in the current generation, and any plain row write after
  an earlier backup was rolled back by the restore); when `created_at_ms <
  trimmed_before_ms`, or when `journal_gap_gen` is set and `sent_generation`
  is `None` or `< journal_gap_gen`, non-execution cannot be proven and the
  uncertain key is treated as `Unknowable` (CALL-10). A page that shows the
  instance of a settled event can first get a `frame` with the same outcome and
  what the event changed in the tab
  ([CLIENT-144](09-client-and-rendering.md)).
- **CALL-20.** The retry key is scoped to the acting principal and the
  target (STORE-15), and not to a session or a connection. A redelivery or
  a query from another session of the same principal finds the event,
  after a reconnection, a restart of the client's process, and a restart
  of the server. A session of another principal finds nothing, and its
  query gets the response an unknown identifier gets.
- **CALL-21.** An outcome is checked for delivery each time it is sent, as
  CALL-15 says, against the labels and the grants current at that time
  (LABEL-52). A sender who could read its result when the event ran and
  cannot now receives `Withheld` or `Undisclosed`. A principal who can no
  longer open the space receives the refusal of a space it may not open
  ([Spaces and membership](21-spaces-and-membership.md)). The event stays
  settled in every case, and nothing runs again.
- **CALL-22.** An outcome is kept for the retry window (STORE-65). The
  window is stated to every session when it opens
  ([CONN-9](17-connection-and-compatibility.md#opening-a-session)), so a
  client knows how long an uncertain event can still be resolved. A
  record that a product needs for longer is a row its pattern writes, and
  not the outcome.
- **CALL-23.** The recorded outcome, as its principal can retrieve it, is the
  _receipt_ of the event, and it gives three things. An action runs at most once
  for one client event identifier, for as long as the engine runs: a second
  sending within the retry window finds the record (STORE-15), and one after it
  is refused (STORE-17). The result is stored with the record, in the
  transaction that commits the handler's writes (STORE-19), so no position
  exists at which the action took effect and its result is not recorded. And a
  client that derives the identifier from what caused the action, as
  [EFFECT-43](10-effects-and-agents.md#tools) does for a tool call, sends the
  same event however often the cause is handled. The engine signs no receipt and
  issues no token for one. A party other than the sender that needs to know an
  action took effect reads the rows the action wrote, under its own access.

### A commit and an effect

A handler may enqueue a request to a sink and may not wait (LANG-41). The
event settles when its batch is durable. The request leaves afterward
(EFFECT-11), and its response is a later event.

- **CALL-24.** An outcome reports the handler's commit. It holds nothing
  about a request the commit enqueued: not that one was enqueued beyond
  what the verb's interface declares (PLAN-51), not whether it has left,
  and not its response.
- **CALL-25.** A caller follows an effect through rows. The response's
  handler writes rows of the pattern, and the caller reads them through an
  exported view. A verb that is meant to let its caller follow one request
  returns, as its result, a reference to a row that the response's handler
  writes. Values that are shown before a response is complete arrive as
  `stream` messages on a subscription
  ([EFFECT-33](10-effects-and-agents.md#streaming)).
- **CALL-26.** No message cancels an event. An admitted event settles in
  its batch, within the bound its fuel gives. A client that stops waiting,
  or whose connection ends, cancels nothing: the event settles and its
  outcome is kept. Work that continues over many events, such as an
  agent's run, is stopped by a verb its pattern exports (EFFECT-39), and
  that verb is called like any other.
- **CALL-27.** A verb returns one result. Nothing streams from a handler,
  and a caller that wants many rows reads a view.
- **CALL-28.** A shown result carries its computed label, joining the
  observations in a compound value. A shown refusal detail carries
  the label of that detail. The server checks the current viewer on
  each delivery, including a lookup, and omits both the identifier and
  entry when it withholds the observation. In particular a hidden row
  contributes no dictionary entry (LABEL-33, DATA-61). The optional
  tagged fields of the receipt use tag 1 for a result and 2 for a
  detail. Tag 5 carries the label of the disposition when the receipt
  shows only that observation, including a refusal without detail. A
  detail the client skips still occupies the detail slot and rules out
  tag 5. Each tag carries a nonzero session label identifier (u32)
  followed by its length-delimited kernel label (CLIENT-20). A lookup
  can thus be read without a subscription.

  A stored receipt keeps the full label with the disposition clauses
  first. Its identifier is zero for a single label. Where the result
  adds limits, the identifier is `0x40000000` plus the number of
  disposition clauses. Delivery replaces it with the current session's
  identifier for the label actually shown.
- **CALL-31.** An event can write a value that the installed version has no
  field for, because its instance runs an earlier version (LIFE-15). The
  event commits without that value. The reply to it then carries tag 4. The
  sender gets the tag only where the event itself wrote the value, the
  value is not the default that the instance reads there, and the sender
  may read the value's label and the row. A value whose label has a time
  limit is not reported, because the time can pass before the reply is
  delivered. A person with the role `sender`
  may read a row only if its label names them (SHARE-15). A reply that is
  not `committed` has no such tag, and no other session is told. Where a
  handler calls a verb of such an instance, the call can lose a value too.
  Then neither the handler nor the sender is told, and only the log of the
  server names the field.

  The tag names the lost fields for a session that may fetch the source of
  the instance's plan at that moment (LABEL-96), which contains the names.
  A program such as `cf call` gets the same names as a page in that session.
  A session that may not read the source gets the tag without a name. The content is then
  empty. Otherwise it is a flag for a lost value that has no name here, and
  one to 8 names, each of one to 128 UTF-8 bytes. A decoder refuses any
  other content. The tag never holds the value.

  The recorded outcome does not hold the tag, so a repeated event and a
  lookup answer without it. A client that does not know the tag skips it.
  The page shows a message where it shows a refusal and inserts the names
  as text. The command line prints `not_kept`.

### Four callers

Each sequence below is what the named client does. In each, the bakery's
`orders` instance exports a verb `add` that creates an order and returns
it.

**The command line.** A person runs `cf call` with an address and
arguments. The command resolves the address, describes the verb (recording
the space's `generation` from `described` as `sent_generation`, READ-4),
encodes the arguments, and writes the client event identifier,
`sent_generation`, and the logical invocation to a journal file before it
sends.

1. The command sends `event`. The server admits it, runs it, syncs, and
   sends a `frame` with a committed outcome whose result is the new order.
2. The command prints the order's address and the position, removes the
   journal entry, and exits with status 0. For `Refused` it prints the
   class and the detail it was given and exits with a status for that
   class. For `Undisclosed` it prints that the action was received and
   that its result is not available, and exits with a status of its own.
3. If the connection ends before the frame arrives, the command opens a
   new session and queries `outcome` (CALL-18) first: if `Settled` or
   `Admitted`, it reports or waits for that outcome; if `NotRecorded` cannot
   exclude a `journal_gap_gen` after `sent_generation` or falls before
   `trimmed_before_ms`, it reports `Unknowable` without resending (CONN-16,
   CALL-10); and when `NotRecorded` proves non-execution, it re-signs and
   sends the journaled invocation once. One order exists in every journaled
   case.
4. If the process is killed, the next run of `cf` finds the journal entry
   and reports it. `cf outcome` sends the query of CALL-18 for it.

**An agent's tool call.** The harness derives the client event identifier
from the model's response and the call's ordinal, as EFFECT-43 does for a
dialog, so a response handled twice sends the same event.

1. The harness sends `event` and gives the model the committed result as
   the tool's result.
2. Where the result is `Withheld`, the tool's result says that the action
   was taken and that its result is not available to the agent. Where the
   outcome is `Undisclosed`, it says that the action was received and
   nothing more. The harness does not send the action again in either
   case.
3. After a restart, the harness queries `outcome` (CALL-18) first for each
   unsettled call under its derived identifier (entering `Unknowable` if a
   `journal_gap_gen` cannot be excluded, re-signing and sending once only
   when `NotRecorded` proves non-execution) and continues from the recorded
   outcomes.

**A reviewed action.** The agent's tool call is stored as a proposal
(EFFECT-45). A person confirms it on a trusted surface.

1. The shell draws the surface from confirmed rows and signs the
   zero-round-trip gesture evidence over the session anchor and the
   disclosed values (CLIENT-65).
2. The shell sends `event` with the evidence. The commit verifies the
   signature, recomputes the disclosure digest, consumes the gesture digest
   (CLIENT-69), and records the outcome in one transaction.
3. If the response is lost on the same session, the shell sends the same
   signed message again: the server returns the recorded outcome and
   consumes nothing a second time. If the connection dropped instead, the
   shell queries `outcome` (CALL-18) on the new session, taking the
   recorded outcome if the action had settled and asking for a fresh
   gesture on the refreshed surface if the action had never been admitted.

**A background worker.** A service delivers each of a queue of jobs by
calling a verb. It derives the client event identifier from the job's
identifier and the step, and it keeps no journal.

1. Before it calls, the worker sends `outcome` for the derived identifier.
   A settled outcome means an earlier run of the worker took this step,
   and it moves on.
2. Where no record is held and the job is newer than the trimmed time,
   the worker sends `event`.
3. Where the job is older than the retry window, the worker does not
   send. It reads the rows the step would have written and decides from
   them.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A tool has a second path to write that a browser does not use, and the two disagree on checks or on what is recorded | CALL-1, LIFE-49 | T-CALL-1 | E-031 |
| A caller that lost a response cannot tell whether its action ran, and sends it again as a new action | CALL-10, CALL-18, CALL-20 | T-CALL-2, T-CALL-3 | E-032 |
| An outcome found after a reconnection is tied to the old session and is gone | CALL-20 | T-CALL-2 | E-032 |
| A committed event whose result is confidential is reported to its sender as a failure, and the sender repeats it | CALL-16, CALL-17 | T-CALL-4, T-CALL-5 | E-033 |
| A sender tells from an outcome whether a row it may not read exists | CALL-15, CALL-16, LABEL-33 | T-CALL-4 | E-033 |
| A confidential result makes the whole outcome unreadable, so a caller cannot learn that its own public action committed | CALL-15, CALL-17 | T-CALL-5 | E-033 |
| An outcome delivered later is filtered by the access the sender had when the event ran | CALL-21 | T-CALL-6 | E-034 |
| A `busy` or a rejected message leaves a record, and a later sending is treated as a redelivery of something that never ran | CALL-6, CALL-7 | T-CALL-8 | E-032 |
| An outcome reports that an effect completed when only its request was committed | CALL-24, CALL-25 | T-CALL-10 | E-035 |
| A client that disconnects is taken to have canceled, and a half-finished action is rolled back | CALL-26 | T-CALL-10 | E-035 |
| A string argument that has the form of an address is followed as a reference | CALL-4, DATA-60 | T-CALL-12 | E-021 |
| An outcome carries an ingress identifier or a batch number, from which a caller counts other principals' events | CALL-13 | T-CALL-1 | E-033 |

## Tests

- **T-CALL-1. One contract.** One event, sent by a browser, by a row client,
  and by the setup tool, with equal arguments, gives equal rows, labels, and
  outcomes. Each disposition, each reason class of CALL-14 (including
  `expired-burst` and `stale-render`), and each budget bound of CALL-29
  (including `unsealed-chain` and `batch-pair`) is encoded and decoded.
  Apart from the positions CALL-13 lets the caller see, no byte of any
  outcome differs between two runs in which another principal sent a
  different number of events to the space.
  A handler calls a verb of an instance that it finds in a field, a row of a
  list, its event, or session-scope state. The event of a button that is
  bound to the handler commits as the handler's exported verb does. The
  called verb runs as the person who pressed, and the rows that it creates
  belong to the called instance. A person who may not call that verb gets
  `role`, and it writes nothing.
- **T-CALL-2. A lost response.** The connection is cut after a batch is
  durable and before its frame is sent. The client sends the event again
  on a new session: it receives the recorded outcome, and the handler ran
  once, counted by the rows it creates. The same holds after a restart of
  the server, after a restart of the client's process from its journal,
  and from a second session of the same principal that never sent the
  event. A session of another principal that sends the same identifier
  runs a new action.
- **T-CALL-3. The query.** A query returns settled with the outcome, then
  admitted for an event held in the queue, then not recorded for an
  identifier that was never sent. A query admits no event, counted in the
  event table. A query from another principal gets the response an unknown
  identifier gets.
- **T-CALL-4. A success the sender cannot observe.** A verb branches on a
  row its caller may not read and commits in both arms. In two worlds that
  differ only in that row, the caller receives the same bytes, which are
  the `Undisclosed` outcome, and a redelivery returns it again. A viewer
  who may read the row sees the writes of the arm that ran in each world.
  The command line exits with the status for an undisclosed outcome and
  does not send the event again.
- **T-CALL-5. A result the sender cannot read.** A verb that branches on
  nothing confidential returns a confidential value. Its caller receives a
  committed outcome with the result withheld, with positions, and with the
  minted entry of a row it may read. A minted entry of a row whose
  existence the caller may not read is absent in both of two worlds that
  differ in whether that row was created.
- **T-CALL-6. Access that changes.** A caller sends an event and reads its
  result. Its access to the result's label is then withdrawn. A redelivery
  and a query each return the committed outcome with the result withheld.
  After the caller is removed from the space, each returns the refusal of
  a space it may not open. The handler ran once.
- **T-CALL-7. Retention.** After the retry window, a redelivery is
  rejected as `expired` and a query says that no record is held and names
  the trimmed time. The handler does not run a second time. An event
  created after the trimmed time and reported as not recorded has written
  no row.
- **T-CALL-8. Responses that are not outcomes.** An event that is returned
  `busy` and sent again runs once. An event rejected as `invalid`, and one
  rejected as `not-found`, leave no record, and a query for each finds none. In
  two worlds, one in which a named row does not exist and one in which it exists
  and the caller may not read it, the `rejected` response has the same bytes.
  An event larger than one event may be is rejected as `budget` with the
  bound `event-bytes` and its value, a `sealed_burst` + `event` pair larger
  than one empty batch is rejected as `budget` with the bound `batch-pair`
  and its value, and a late `seal` or `LiveBurst` after `seal_deadline_ms`
  is rejected as `expired-burst` naming `burst_id`, each leaving no record
  so a query finds none (while a settled `stale-render` refusal records its
  `Refused` outcome). An event whose
  commit would change more pages than one commit may is refused as `budget`
  with the bound `commit-pages` and its value, writes no row, and is
  recorded. After each, the space commits a smaller event and answers a
  read.
  An event of the size `welcome` states, whose handler stores each of
  1,000 records it carries, commits, and so does an event that carries
  one text value of the size `welcome` states.
- **T-CALL-9. A plan that changes.** An event is sent while an upgrade is
  queued ahead of it. Where the verb's argument contract still accepts
  the event, it runs under the new plan and commits. Where it does not,
  the outcome is `plan-changed`, it is recorded, and a redelivery returns
  it.
  An upgrade adds an optional argument whose name sorts before the others. An
  event from the older page commits, and each value is in the field of its
  name. An upgrade that renames two arguments of one type gives such an event
  `plan-changed`, also where the order of the names is another one.
  A press of a button commits, its response is lost, and an upgrade makes
  the verb of the button's handler an export of another handler. The same
  event sent again gets its recorded outcome, and a new press from the older
  page gets `plan-changed`. Neither runs the other handler.
- **T-CALL-10. Effects.** A verb enqueues a request to a sink that is held
  for a stated time. The outcome arrives before the sink is called and
  holds nothing about the request. The caller disconnects, the response
  arrives, and its row is written. An agent's run continues after its
  starter disconnects and ends when `stop` is called from another session
  of the same principal.
- **T-CALL-11. A reviewed action sent twice, and logical invocation across
  restart.** Evidence for one gesture is sent, the response is dropped on
  the same session, and the same message is sent again: the gesture digest
  is consumed once, the handler ran once, and both sendings end with the
  same outcome. Across a dropped connection for a reviewed action—tested
  when lost before admission, while admitted and awaiting sync, after commit
  within the retry window, after commit and effect dispatch followed by
  restoring an earlier backup inside the retry window (both with a complete
  `SERVER-49` restore journal returning `Settled` with no second effect and
  across an operator-forced `journal_gap_gen`—including after a later
  journaled write and a second restore of the original pre-gap backup—entering
  `Unknowable`), and
  after commit followed by a retention trim past `created_at_ms`—the new
  session queries `outcome` first: it requires a fresh gesture only when
  `NotRecorded` proves non-execution (without accepting re-signed old
  evidence), waits when `Admitted` until settled without re-prompting,
  applies the recorded outcome when `Settled`, and enters `Unknowable`
  without re-prompting or resending when `NotRecorded` falls before
  `trimmed_before_ms` or across an unjournaled restore gap. When
  a piggybacked `sealed_burst` + `event` pair exceeds `SERVER-22`'s
  single-batch cap, `rejected` with class `budget` and bound `batch-pair`
  leaves both keys unconsumed so sealing the burst first and sending the
  event second succeeds. After a client process restarts following a plan
  upgrade
  while holding an unsettled ordinary event with a pending dependency and a
  session-scope input, reconnecting replays the retained logical invocation
  (`plan` hash, dependency, and session-scope input intact) and settles
  under CALL-8 and CLIENT-44.
- **T-CALL-12. References in arguments.** An address in a reference
  position of an event type is resolved and the handler receives the
  reference. The same text in a string position is a string, and no row
  is read for it. An address the session may not resolve gives
  `not-found`.
- **T-CALL-13. Kill.** The server is killed after admission, after the
  run, after the sync, and before the send, for one event each. After
  each restart the client sends the event again, and in every case the
  handler's rows exist once and the outcome is the same.
- **T-CALL-14. A remote basis.** A commit that needs a freshness fence
  from a server that does not respond is refused with the class
  `unavailable`. The refusal is recorded, a redelivery returns it, and a
  new event sent after the server responds commits.
- **T-CALL-15. Labels on outcomes.** Round-trip the tagged fields across
  clients. Resolve a committed result and a refusal detail in one
  session, repeat the lookup, and verify that a session below the
  detail's clearance receives neither the detail nor its label atoms. An
  instance on an earlier version writes to a field that a save removed. Only
  the reply to that event says that a value is not kept (CALL-31). It names
  the field for a reader of that revision, including a program without an
  open page. A session with a read bound gets no name. A `sender` whose row does not name them
  gets no such notice. Refuse too many names and names that are too long.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) defines handlers, their
  context, and how a handler refuses.
- [Compiler and plan](03-compiler-and-plan.md) puts each verb's event
  type, result type, declared effects, and requirements in the interface.
- [Store and commit](06-store-and-commit.md) admits events, records
  outcomes, and sets the retry window and retention.
- [Labels and policy](08-labels-and-policy.md) gives each part of an
  outcome its label.
- [Client and rendering](09-client-and-rendering.md) defines the `event`
  message and what a predicting client does with an outcome.
- [Effects and agents](10-effects-and-agents.md) defines requests,
  responses, streams, and an agent's `stop`.
- [Connection and compatibility](17-connection-and-compatibility.md)
  states the retry window to a session.
- [Addresses](18-addresses.md) defines the address a reference position
  may carry.
- [Interface and reads](19-interface-and-reads.md) is how a client reads a
  verb's types before it calls.

## Rulings needed

This module states no rule about what a label is. Two of its requirements
apply rules of [Labels and policy](08-labels-and-policy.md) in a way the
specification has to confirm, and each is a row of
[Rulings needed](08-labels-and-policy.md#rulings-needed):

| Item | Why it needs a ruling |
| --- | --- |
| The parts of an outcome delivered under separate labels | CALL-15 gives the disposition, the result, and each minted identifier a label of its own. That the disposition's label is the branch label and not the join with the result's is an inference from LABEL-30. |
| What the sender of an undisclosed outcome learns | CALL-16 tells the sender that its event is settled. Every admitted event settles, so the fact depends on no data, but when it settles is a timing the sender observes. |

## Open questions

- **How long one event may hold a space's writer.** A space has one
  writer, so an event of 8 MiB is committed while every other event of
  that space waits, for the time its rows, its text index entries, and
  its sync take. `event-bytes` is what bounds that wait. A smaller bound
  shortens it and makes a bulk write send more events, each with a sync
  of its own. The value is the owner's to set from the measured time of
  such a commit.
- **The length of the retry window** is configuration with no default
  (STORE-65). It bounds how long an uncertain event can be resolved, so
  the command line and the harness need it to be hours and not seconds.
- **A status per reason class for the command line.** The classes are
  fixed here. Which exit status each maps to is the command's to state in
  its own document.
- **A release for an acknowledgment.** A pattern whose handler must branch
  on confidential data, and whose callers should still learn that the
  action was taken, needs a declared release of that one fact. Whether a
  policy can state one is the specification's to say.
