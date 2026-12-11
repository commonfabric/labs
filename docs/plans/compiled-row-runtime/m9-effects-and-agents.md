# M9 Effects and agents

Milestone 9 of [the implementation plan](README.md). It connects the engine
to the outside: sinks and connectors, the outbox, requests issued by derived
values, streaming, dialogs, and the agent harness.

Specification:
[Effects and agents](../../specs/compiled-row-runtime/10-effects-and-agents.md).

Needs: Gate A. Compiled patterns that use effects need [M7](m7-compiler.md).
The work packages on requests from derived values need the ruling on that
row of
[Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Why effects are their own milestone

`fetch`, `generateObject`, a dialog, and an agent look to an author like
derived values. Underneath, each is a request that leaves the system, a
response that comes back with the sink's integrity and not the author's, and
a durable record that makes a retry safe. Those three facts have to hold
before the first pattern uses one, because a request sent twice or sent to a
sink that may not see it cannot be taken back.

## Work packages

M9.1 first. M9.2 and M9.3 at the same time. M9.4 needs M9.2 and the ruling.
M9.5, M9.6, and M9.8 need M9.4. M9.7 last.

### M9.1 Tests against a sink the test controls

- [ ] **Goal.** A test sink records every request it receives, with its
      time and bytes, and answers as a test tells it to: at once, late,
      never, in chunks, or with an error.
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/effects/` and the test sink.
- **Tests to write.**
  - A request whose label does not flow to the sink's ceiling is never
    sent. The sink's record is empty.
  - A request that passes the commit check and is then held before
    dispatch: the sink's ceiling is tightened, the principal's grant is
    revoked, the request expires, or it is canceled. In each case the
    dispatcher's second check (EFFECT-11, step 2) stops it, and the sink's
    record is empty.
  - A crash at each step between writing the outbox row and recording the
    response sends the request at most once to a sink that deduplicates by
    key, with the same idempotency key each time, and the response is
    recorded once.
  - The same crashes against a sink that does not honor idempotency keys.
    A restart that finds an attempt reserved and no egress record fences
    the request, sends nothing again, shows it to the space's owner, and
    records a response of kind `unknown` (EFFECT-12).
  - A derived request with no consumer sends nothing. With a consumer it
    sends once per distinct digest. Two viewers of one label class share
    one request.
  - A request whose inputs change ten times in a second sends a bounded
    number of requests, and a superseded response is not shown.
  - A response's rows carry the sink's integrity. A handler that requires
    the author's integrity refuses to write from them.
  - A stream reaches a display chunk by chunk and writes one commit when it
    ends.
  - The paired-worlds test with a sink as an observer: two states that
    differ only in data the sink may not see send it identical requests.
- **Done when.** Each fails for the reason it states.

### M9.2 Sinks, ceilings, and the outbox

- [ ] **Goal.** A sink is declared with its ceiling and its integrity. A
      handler or rule enqueues an outbox row in its commit. A connector
      delivers it after the commit is durable and records the response as an
      event.
- **Read first.** Effects and agents: "Sinks", "The outbox". Labels and
  policy: LABEL-8, and the commit check on outbox entries.
- **Files owned.** `runtime/core/exec/src/outbox/` and the connector
  interface in `runtime/core/server/`.

### M9.3 Connectors

- [ ] **Goal.** Connectors for HTTP fetch and for the model provider the
      product uses, behind the interface of M9.2, each with a deduplication
      key where the sink supports one.
- **Read first.** Effects and agents: "Sinks".
  `docs/development/DEPENDENCIES.md` before adding a dependency.
- **Files owned.** `runtime/core/server/src/connectors/`.
- **Rules.** A connector runs outside the core and passes bytes.
  Credentials and API keys are configuration. The server host adds them at
  the send step, and they are never in a plan or a row. An idempotency key
  is not a credential: it is minted by the core, stored in the request's
  row and in the attempt record (EFFECT-10, EFFECT-11), and sent again
  unchanged after a crash.

### M9.4 Requests from derived values

- [ ] **Goal.** A derived value that issues a request compiles to three
      nodes: the request with its digest, a rule that fires when the
      request has a consumer and no response row exists, and a response
      relation. The rule writes a response row in state `pending` and the
      outbox row in one commit, so a second firing finds the pending row
      and enqueues nothing. A response row is keyed by the instance, the
      call site, the digest, the label class of the request, and the
      freshness bucket where the call site declares one.
- **Needs.** The ruling.
- **Read first.** Effects and agents: "Requests from derived values".
- **Files owned.** The lowering in `base/pattern-compiler/` and the rule
  template in `runtime/core/exec/`.
- **Rules.** Only a repeatable effect is admitted in derived position
  (D14). An effect that changes the world is issued from a handler. Who is
  charged for a request that a view triggered is configuration (EFFECT-53),
  and a request with no payer configured is not issued.
- **Tests.** Two viewers of different label classes whose requests have the
  same payload hold two response rows, and neither reads the other's. A
  call site with a freshness interval reads a new row when the bucket
  changes. Demand that fires the rule twice before the response arrives
  enqueues one request.

### M9.5 Streaming

- [ ] **Goal.** A response's chunks reach subscribed displays as they
      arrive, without a commit per chunk, under the response's label.
- **Read first.** Effects and agents: "Streaming".
- **Needs.** M8.2, for the template holes a stream fills.
- **Files owned.** `runtime/core/exec/src/streams/` and
  `runtime/row-client/src/streams/`, a directory no package of M8 owns.

- **Local evidence.** The opt-in loopback fixture binds a compiled
  `effectText` slot to an exported handler. Chromium receives live chunks
  through the host and displays markup literally. The test revokes a session
  with a partial response visible and observes the text clear. The native
  socket test observes 500 parts with no SQLite changes from chunk delivery.
  A settled response is durable and may be retrieved after restart.
  The [partial-stream recovery rehearsal](../../../runtime/core/server/tests/effect_stream_recovery.py)
  kills the server after two delivered parts. An idempotent connector receives
  the same request key and payload. The new attempt starts with an empty
  chunk buffer. A dispatched non-idempotent attempt settles as unknown
  without being sent again. Both outcomes have one durable terminal row.
  The text ceiling accepts 32,768 decoded UTF-8 bytes and refuses the next
  byte without storing the partial response.
- **Open.** General demand-issued requests still depend on the M9.4 ruling.
  This fixture has session-owner checks and connector label checks. Broader
  label classes and shared display grants need separate evidence.

### M9.6 Dialogs, agents, and tools

- [ ] **Goal.** A dialog is a relation of messages, a handler that adds
      one, and a rule that requests the next turn. A tool call is an event
      to a verb, run with model-output integrity. The agent harness reaches
      the engine as a connector that calls verbs.
- **Read first.** Effects and agents: "Dialogs and agents", "Tools".
  The harness's own documentation under `runtime/cf-harness/docs/`.
- **Files owned.** The dialog library in `base/pattern-language/`, and the
  harness's adapter.
- **Rules.** What a model's output may write is decided by integrity at
  commit, as any other write. The harness's CFC enforcement is under the
  correspondence procedure.

The opt-in public `scheduleLoopbackRecord` handler site has a separate
locked sink identity from the streaming text fixture. A complete response
must contain a record with a string `answer` and unsigned 32-bit
`count`, with no additional fields. The host reads at most 32 KiB plus
one byte and limits `answer` to 8 KiB. A malformed complete response
settles to `error` with no structured value or response integrity. A
truncated response remains a transport failure under the existing
idempotency contract. The caller reads a settled result through the
existing authorized effect status route.

The compiled-pattern test holds the first connector attempt across a
process kill, verifies the same external idempotency key on reopen, and
compares the retained value after a second reopen. A wrong field type,
an extra field, a text frame, an overflowing count, and an oversized
frame all fail decoding under T-EFFECT-14. Dialogs, model-origin tool
admission, derived issuance, and production connectors remain open.

The local `scheduleLoopbackTool` fixture can return one data-only
proposal. The loopback fixture's optional `tool` binding names its
`handle`, `workload`, installed plan `digest`, `proposer` verb, and
target `action`. The outbox retains that binding, the
target's compiler-emitted scalar input contract, and the store
generation. The connector receives the handle and no session credential.
The response alone cannot run a verb. The proposal owner can confirm it
through `POST /api/effects/{id}/confirm-tool`. The ordinary writer checks
current session role, binding, response visibility, argument names and
types, and the target handler's own preconditions. A distinct durable
receipt keyed by effect ID retains the outcome for ordinal zero. Restore
advances the store generation and fences proposals from the old
generation.

The native fixture holds an attempt across a process kill, verifies the
same key on retry, confirms the proposal as the current writer, and
compares receipts across reopen. It refuses a foreign caller, a demoted
writer, an unknown handle, wrong or extra arguments, and an ordinary verb
precondition failure. Cancelling an in-flight proposal prevents
confirmation. The test drives one opt-in public, unlabeled tool with at
most 16 string, Boolean, or safe Integer arguments. It exercises
authenticated caller confirmation. Hardware-backed gestures, general
agent/dialog state, and autonomous model-origin commits remain open.

The local release build measured 249,806 compressed bytes for the cold
Wasm module and 533,486 bytes across the cold, search, and text modules.
The separate FlatMap profile measured 253,971 compressed bytes.

### M9.7 A workload with effects, and its figures

- [ ] **Goal.** One existing pattern that uses `generateObject` and one
      that holds a dialog are rewritten, pass their originals' tests against
      the test sink, and report time to first chunk on screen and commits
      per response.
- **Role.** One implementer, the measurer.

The local [Product idea sample](../../../row-patterns/samples/product-idea.tsx)
uses the assertions in the
[original error-handling test](../../../patterns/dev/gideon-tests/test-generateobject-error-handling.test.tsx)
as its browser oracle. The original's mock run passes 12 assertions. The
[compiled acceptance](../../../runtime/core/server/tests/product_idea.py)
installs from source, renders AquaPot, its description and numeric price, then
switches to an unavailable result for the original second prompt. It also
rejects a malformed typed reply without displaying its fields. The test checks
the visible pending/result flags, independent actor denial, restart and exact
replay. A separately compiled availability pattern exercises the same generic
record path with different fields, boolean state and a fractional number. No model or cloud credentials are involved.

In one local debug Chrome run, the success first displayed pending at 29.1 ms
and the product at 95.4 ms from submit. The unavailable result first
displayed at 87.6 ms, and the malformed reply's error displayed at 84.5 ms.
These browser mutation timings include the test barrier that holds the local
connector until pending is visible. They describe single synthetic trials,
including test coordination. The main SQLite WAL counted four commits per
turn: admission, dispatch reservation, terminal egress recording, and terminal
publication. Each turn wrote one response row and emitted no partial object
chunks. Restore-journal writes and physical syncs are outside this counter.

The local fixture issues the request from an explicit Generate action.
Automatic demand from the default or edited input, durable request-value
deduplication across different actions, and reattaching the browser to a
previous result on reload remain open. The certified provider needs its sink
binding and label ruling.

The [local Chatbot](../../../row-patterns/samples/local-chatbot.tsx) rewrites
the explicit send and Clear interactions from the
[original Chatbot test](../../../patterns/system/chatbot/chatbot.test.tsx).
That original passes four assertions with its own fetch and model mocks.
The [local Chromium test](../../../runtime/core/server/tests/local_chatbot.py)
covers the placeholder title, submitting the same inline text, an assistant
error turn with pending cleared, and emptying the transcript. It also covers
a successful streamed reply, isolation from an independent caller, Clear
during a held reply, and exact effect receipts after server restart. The
durable cutover accepts the previous transient artifact and preserves its
receipt without treating a locally cleared turn as visible. Two same-actor
browser contexts see the same authorized transcript current after Clear
and regain its later retained turn after host restart.
The recovery rehearsal also commits Clear while the first reply is still
partial, queues a newer turn and kills the server. The authorized dialog
retains only the newer turn through restart and delivery. The caller can
still retrieve the earlier terminal effect by its explicit receipt, and
replaying Clear preserves the newer turn.

In one local synthetic run of the durable slice, the first chunk appeared
43.1 ms after submit and the error appeared at 64.6 ms. The fixture holds
the next chunk to measure zero main WAL commits for chunk delivery and two
commits for terminal recording and publication. The figures include test
coordination. Clear adds one ordinary event commit. The terminal response
remains durable even when Clear hides its turn.

The authored Stop control requests cancellation of the caller's current
turn. Chromium verifies the resulting state in both same-actor tabs and a
stale Stop from a tab that lost the turn to Clear. The host refuses a foreign
caller or an unrelated verb. The loopback check also stops a queued turn
before dispatch, exercises a dispatched non-idempotent turn that settles as
unknown, and verifies both through restart. Stop does not attest to what
an external connector did after dispatch.

The local text box sends plain text directly. It does not resolve attachment
tokens. The model list, provider-generated title, pinning, tools, and prior
conversation context remain open. The connector receives only the
explicitly submitted prompt. The added transcript reads reuse caller
identity and effect-response label checks. No policy or sink ceiling changes
admit a private history export.

### M9.8 Embeddings for search

- [ ] **Goal.** `embed` is a request from a derived value whose response
      type is a vector of its sink. The sink's binding names the model and
      the dimension, and both are part of the request's digest. The vector
      index of [M4.10](m4-views-and-demand.md) is a consumer of each row's
      request, so a row's embedding is requested when its text is written.
- **Needs.** M9.4.
- **Read first.** Search: "Embeddings". Effects and agents: "Requests
  from derived values".
- **Files owned.** The embedding response type and its decoding in
  `runtime/core/exec/src/effects/embed/`, and a test connector that
  returns fixed vectors in `runtime/core/workloads/search/`.
- **Rules.** The embedding sink is repeatable. A text whose label does not
  flow to the sink's ceiling is never sent. No vector from one model is
  compared with one from another.
- **Tests.** T-SEARCH-8 and T-SEARCH-9.
- **Done when.** The search workload runs with its vectors from the test
  connector, and its figures are taken again.

A source-authored public handler can explicitly schedule a fixed local
embedding connector for a text write. The durable request identifies the model
and dimension. A matching finite response populates a maintained Euclidean
index only while its input text, admitted writer, label state, writer generation,
and latest request still match. A newer write or delete invalidates the prior
result in the ordinary commit. Switching the configured model starts a separate
index namespace.

Explicit and scheduled dispatch use the same current binding, writer, job,
model, dimension and restore-generation checks. A queued stale request settles
without opening the connector and the dispatcher continues to the next request.
Fresh installed plan identities include the verified embedding declaration, so
query target and window limit participate in the digest. Reopening a legacy
operator-installed pattern pins its previously retained declaration and keeps
the old plan and vector index identity for exact replay. A legacy developer
catalog kept only a raw plan digest, with no retained declaration to verify.
The host refuses to adopt an unproven query for that existing catalog workload.

The HTTP fixture checks restart and exact provider identity, stale completion
after replacement and delete, invalid responses, refusal with protected policy,
and agreement with an independent exact nearest calculation. On a disposable
debug server with 100 records and four concurrent writers, event submission
through complete index catch-up took 4.43 s. The first read after catch-up took
1.52 ms and 30 warm reads had 1.15 ms p50 and 1.40 ms p95.

A 1,000-record trial with four writers took 57.48 s through index catch-up.
The first read after restarting the server took 3.29 ms, with warm p95 of
1.35 ms over 30 reads. The operator supplied the index binding.

The derived `embed` request, payer and issuance rules remain under M9.4/D14.
The event-owned fixture does not qualify the 1,000-row derived edit in
T-SEARCH-8 or the embedding search scale targets.

## Gate

- M9.1 passes, including after a restart at each step.
- No request reaches a sink whose ceiling its label does not flow to, in
  any test.
- M9.4 to M9.6 and M9.8 are merged, or recorded as waiting for a
  ruling.
