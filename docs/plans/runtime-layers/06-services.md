# A service works in every space, and the label decides what it receives

A pattern that asks a model works in every space of a deployment, for everybody
who may use it, also with private text and after an update. An operator adds one
entry for the model and nothing for a space, a pattern or a person. `agent()`
works without an installed queue. This carries out statements 2, 5 and 10 and
check 2 of the guide. The entries and the calls without private text are built
([Configure services](../../development/cf.md#configure-services)).

**Decided by the owner:**

- A service that the operator configured may receive what the person who asks
  may read, unless the label forbids it (specs#166, §18.3.7).
- An operator may declare a web API, such as a map or the weather, a service of
  the deployment.
- A request that a page causes counts for the person who asked, and not for the
  creator of the pattern (labs#10970).

**Assumes:** such a request needs no press, because it adds no reader.

## Today

Paths are in `runtime/core/`. An entry of `services` in `server.json`
(`server/src/launch/services.rs`) is found by the name of the effect alone.

**The person who asks decides what is sent.** `LabelDictionary::may_send`
(`kernel/src/denied.rs`) says whether they may send a value to the recipient of
the service. A page asks it before it shows a request as pending
(`Requests::ask` in `server/src/directory/application/demand.rs`), a commit asks
it for each request (`submit_using`), and so does each attempt (`verify`, both
in `exec/src/outbox/mod.rs`).

**An `everyone` service takes requests only from a space that everybody may
read** (`SinkSpec::serves`, asked in the same three places), because ordinary
data has no clause for its space yet. The request label must also have no confidentiality restrictions. Applying
release rules to an `everyone` service awaits the ruling in specs#166. Plan 2,
change 2 removes the condition on the space.

**The server keeps rates per person in memory.** `max_requests` limits requests
to a service and `maxRequests` limits requests at one site in a pattern
instance. Visitors outside the member list of a space count as one person.
The daily limits on paid requests apply to the whole space. The server stores
the counts after each commit and reads them on restart. A stop between those
writes can lose the count for that commit.

**A press still needs the role `writer`** to send a request
(`Senders::admits`), wherever its answer is written.

**No request of `agent()` is stored.** The call fails at once with
`unsupported` (`Execution::service` in `event.rs`), because nothing could take
the request. Only tests call `register_harness`.

**No server can ask for an embedding.** Nothing in `server/src` fills
`World::embeddings`, and nothing there answers `Read::Embedding`.

## Target

A pattern never chooses an address: `fetch` takes a path. So only a person who
follows a link and the browser of an agent reach an address that the operator
did not list, and there it counts as everyone. The kind `embed` (2c) is
repeatable and idempotent, like `model` and, for GET, `http`, so a page may
cause its requests and they survive a restart.

`recipient` is required for `http` and `post`. `deployment` means that only the
service receives the data and that an answer depends on nothing that another
request sent. `everyone` means that others can see what arrives or read it back
later, as with every API that stores under the one account of the deployment. It
receives only what everyone may read or what a release covers.

The harness asks the kernel with `may_send` too. Plan 2 adds `Unknown` to its
answers. With `Unknown`, nothing is sent until that space has answered.

**The agent queue is the outbox** of the service `harness` of kind `agent`,
which exists without an entry. The space instance shows it:

| View or verb | Meaning |
| --- | --- |
| `requests` | The requests of the person who looks, each with its label: prompt, inputs, state, lease, progress, result. With `all`, the list of the person's requests in every space of this server that the session covers: space, request and state |
| `claim-request` | Takes a request that waits or whose lease has ended. 30 seconds by default, at most 5 minutes |
| `renew-request`, `report-request`, `settle-request` | Only for the session key that holds the lease |
| `cancel-request` | Ends a request that waits or runs. The first of this and `settle-request` to commit stands |
| `remove-request` | After the answer has been applied: deletes prompt, progress and result, and keeps the key, so that the request is never sent again |

Only the person who asked, and a session that acts for them within its
delegation, may use this. They pay for the run of their harness.

## Changes

**2b. The role follows from where the answer is written.** The role test in
`Senders::admits` goes for presses too. A press needs what `needed_role`
(plan 5, change 1) says for the fields that the receiving handler can write. _Tests,_
`stock_effects.rs`: a reader's press stores an answer in their `PerUser` field,
and with a shared field nothing is sent. _A person notices:_ somebody who may
only read can use "Explain this". +100 −50. Depends on plan 5, change 1.

**2c. A search by meaning works on a server.** A service of the kind `embed`
states its model and the length of its vectors. The server fills
`World::embeddings` with it, sends the texts that a page or a rule needs, and
stores each vector as an answer (SEARCH-30 to 33). The field `sinks` of
`server.json` goes with this change, if `commonfabric/infra` has `services` for
every host by then. _Tests:_ `workloads/search/`, and in `cf/tests/services.rs`
a page that finds a row by its meaning; a private row is found by its reader
alone. _A person notices:_ the search by meaning in Topics works.

**5. The harness states services, not labels.** In `harness/`, the label
`GatewayEntry::service` goes: a gateway is a `Service`. `destinations` in
`cf-harness/src/configuration.rs` goes: the open web and sites are `Everyone`. A
tool endpoint states its `recipient` and no `spaces`. `model_destination` in
`loop/src/run.rs` and the test in `loop/src/calls.rs` call `may_send`. _Tests:_
`loop/tests/`, `cf-harness/tests/audit.rs`: private notes reach the model and no
web address, with the reason. +200 −500.

**6. The caller limits the result, or does not.** Remove `ceiling` and
`prompt_confidentiality` of a profile (`records/src/profile.rs`) and the
narrowing in `worker.rs`. `session.open` and a request may state a limit; a
child has its parent's. Values above it are withheld from the model, as now.
Without a limit, the run reads what its person may read, and each write carries
the limits of the conversation (plan 3), also `fabric_save`, whose `Save` has no
label today. Between plan 2, change 2 and this change, the default ceiling
(`init.rs`) names the person, because an empty one admits only what everyone may
read. What the agent writes is then theirs alone, unless everything that it read
fits the target space (plan 2, change 2). _Tests:_ `cf-harness/tests/worker/`:
only its person reads a summary of a private note in a shared list; with the
limit "members of this space" the note is withheld and all members read the
summary; the two-person test of plan 7, change 2. _A person notices:_ an agent
can use private notes with no setup. +400 −900. Depends on 5, labs#11075, plan
2, change 2, and plan 3, change 5, which puts the limit on what is stored.

**7. The agent queue is the outbox.** Five steps:

- The view (`exec/src/space_instance/mod.rs`), the verbs
  (`store/src/schema/admin.rs`), a table `outbox_leases`
  (`store/src/outbox.rs`), and for `all` an index in the catalog, filled as
  `replace_follows` does. `settle-request` joins the limits that the event
  states (before plan 3, `write_bound`) to the label of the request. It and
  `claim-request` go through `restore::mirror`, as attempts do.
- The worker and `cf agent` use them. The worker follows one list for each
  server and records a run in Home by an ordinary verb.
- `cf agent` accepts a session that acts for a person. EFFECT-85 already says
  so, "because an agent has the access of its person", and the server admits the
  verbs that the delegation names. Only the client refuses such a session
  (`cf/src/agent.rs`), and `docs/development/cf.md` and `skills/cf/SKILL.md`
  describe that. A session without these verbs in its delegation gets the
  refusal of the server.
- A run that fails or is canceled records why, with the label of the request.
  Today it says "Agent request failed", and a request without a type records
  nothing (`harness/cf-harness/src/worker.rs`).
- The connector stops writing pattern rows. `progress_marker` and `finish_agent`
  in `event/issues.rs` read the outbox. _Removed:_ `Harness`,
  `register_harness`, `open_request`, `announce`, `stage_notice`,
  `patterns/system/harness-requests/`, Home's `agentNotices`.

_Tests:_ `server/tests/support/request_queue.rs` and `harness_delivery.rs` with
the new verbs; `cf/tests/agent.rs` with two spaces; another member sees no
request, and their worker claims none; two workers of one person run a request
once; after `remove-request` the prompt is not in the store. _A person notices:_
`agent()` works in every space, and the page says if no harness takes the
request within a day. +900 −1,900.

## Later

**3. An answer survives an update.** Do this when a person reports a summary
that an update lost. `Response::installation` in `event.rs` accepts an answer
only for the plan that asked. It then accepts the current plan too, if that has
the receiving handler or call, by the stable identifiers of the lock, with the
same service and response type. _Tests:_ an update while a model works, with the
same and with a changed response type. _A person notices:_ a summary in progress
appears after an update. +120 −60.

**A person's own account,** for example their mail or GitHub. The services above
use the account of the deployment. No change of these plans builds this one. Two
rules of the guide say how it works: the credential is a value that only its
person may read, with a rule that releases it to the service that issued it
(statement 5), and the answer has the person as its only reader. What the person
sends with it goes to the account's service, which counts as everyone if others
can read there what arrives.

A switch "only for services that store nothing" puts a text into a field with an
atom `ServiceHandling<"contracted">`, an entry states the `handling` that the
operator promises (specs#166), and `Recipient::Service` carries it, for gateways
and tool endpoints too.

## Stored data and running clients

- Unknown fields stop startup. The server accepts `sinks` and records the
  identifiers of its bindings so that pages keep their stored answers when
  `commonfabric/infra` switches the hosts to `services`. Only `services` supplies
  connectors. The field `sinks` goes with change 2c.
- For 5 to 7, whoever runs a harness changes `configuration.json` and
  `profiles.json`. Startup names the fields. A stored request with a grant can
  still be read. No deployed `HarnessRequests` instance should have requests;
  look before 7.

## Cost

- Only a space with `has_pending` gets a dispatcher. Measure opening 1,000.
- Anybody who may read an instance can cause paid requests. The limits bound
  their number, not their price (labs#10970). `cf.md` says so.

## Risks

| Risk | How a reviewer notices |
| --- | --- |
| An API that publishes, or that stores and returns, is declared `deployment`, and one person's private text reaches another | The field has no default. `cf.md` asks two questions: "Can anybody else see what arrives?" and "Can a later request read back what an earlier one sent?" |
| Plan 2, change 2 removes the condition on public spaces before ordinary data carries its space, and an `everyone` service receives private data | `a_service_that_everyone_can_read_takes_requests_only_from_public_spaces` in `cf/tests/services.rs` stays and fails |

## Specification

- Module 10: EFFECT-12: the person who asked, not the owner, decides about an
  uncertain request. EFFECT-55, 62 and 64: the queue is part of the space
  instance, without a notice, and a session that acts for the person may cancel
  and remove.
- SPACE-16 and 17, SEARCH-30 to 33, AGENT-26, 39 to 41 and 56, TOOL-13, 37, 38
  and 43, and RUN-15.

**Question for CFC.** Does the rule of specs#166 for models hold for every
service that a deployment provides? Proposed for §18.3.7: "A service of the
deployment may receive what the person who asks may read. Any other recipient
counts as everyone."
