---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M9 Effects and agents

Milestone 9 of [the implementation plan](README.md). It connects the engine
to the outside: sinks and connectors, the outbox, requests issued by derived
values, streaming, dialogs, and the agent harness.

Specification:
[Effects and agents](../../../specs/compiled-row-runtime/10-effects-and-agents.md).

Needs: Gate A. Compiled patterns that use effects need [M7](m7-compiler.md).
The owner has ruled on requests from derived values, in
[Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Why effects are their own milestone

`fetch`, `generateObject`, a dialog, and an agent look to an author like
derived values. Underneath, each is a request that leaves the system, a
response that comes back with the sink's integrity and not the author's, and
a durable record that makes a retry safe. Those three facts have to hold
before the first pattern uses one, because a request sent twice or sent to a
sink that may not see it cannot be taken back.

## Work packages

M9.1 first. M9.2 and M9.3 at the same time. M9.4 needs M9.2.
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
    response has one effect at a sink that deduplicates by key. The
    dispatcher may send the request again after a restart (EFFECT-12),
    always with the same idempotency key, the sink's record shows one
    request carried out, and the response is recorded once.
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
- **Needs.** M9.1, and [C.7 and C.8](contracts-lane.md) for the
  restore-journal retry cases.
- **Read first.** Effects and agents: "Sinks", "The outbox". Labels and
  policy: LABEL-8, and the commit check on outbox entries.
- **Files owned.** `runtime/core/exec/src/outbox/` and the connector
  interface in `runtime/core/server/`.
- **Tests.** The effect-dispatch restore-journal cases of T-SERVER-14,
  T-CONN-6, and T-CALL-11 against the test sink of M9.1 (covering reviewed
  actions, direct-outbox ordinary verbs, and rule-triggered outbox requests).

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
- **Needs.** M9.2.
- **Read first.** Effects and agents: "Requests from derived values".
- **Files owned.** The lowering in `runtime/core/compiler/` and the rule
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
  `runtime/client/src/streams/`, a directory no package of M8 owns.

### M9.6 Dialogs, agents, and tools

- [ ] **Goal.** A dialog is a relation of messages, a handler that adds
      one, and a rule that requests the next turn. A tool call is an event
      to a verb, run with model-output integrity. The agent harness reaches
      the engine as a connector that calls verbs.
- **Read first.** Effects and agents: "Dialogs and agents", "Tools".
  [The Rust harness](../../../specs/compiled-row-runtime/26-agent-harness.md).
- **Files owned.** The dialog library in `base/pattern-language/`, and the
  Fabric provider and worker in `runtime/core/harness/`.
- **Rules.** What a model's output may write is decided by integrity at
  commit, as any other write. The harness's CFC enforcement is under the
  correspondence procedure.

### M9.7 A workload with effects, and its figures

- [ ] **Goal.** One existing pattern that uses `generateObject` and one
      that holds a dialog are rewritten, pass their originals' tests against
      the test sink, and report time to first chunk on screen and commits
      per response.
- **Role.** One implementer, the measurer.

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
  compared with one from another: each vector holds its origin
  (SEARCH-6), a stored one included.
- **Tests.** T-SEARCH-8 and T-SEARCH-9.
- **Done when.** The search workload runs with its vectors from the test
  connector, and its figures are taken again.

## Gate

- M9.1 passes, including after a restart at each step, and M9.2 passes the
  effect-dispatch restore-journal cases of T-SERVER-14, T-CONN-6, and
  T-CALL-11.
- No request reaches a sink whose ceiling its label does not flow to, in
  any test.
- M9.3 to M9.6 and M9.8 are merged, and the product's connectors pass
  the tests of M9.1 that apply to a connector.
- M9.7 is merged: the two rewritten patterns pass their originals' tests,
  and their figures are in the record.
