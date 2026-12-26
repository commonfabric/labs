# A service works in every space, and the label decides what it receives

A pattern that asks a model works in every space of a deployment, for everybody
who may use it, also with private text and after an update. An operator adds one
entry for the model and nothing for a space, a pattern or a person. `agent()`
works without an installed queue. This carries out statements 2, 5 and 10 and
check 2 of the guide.

**Decided by the owner:**

- A service that the operator configured may receive what the person who asks
  may read, unless the label forbids it (specs#166, §18.3.7).
- An operator may declare a web API, such as a map or the weather, a service of
  the deployment.
- A request that a page causes counts for the person who asked, and not for the
  creator of the pattern (labs#10970).

**Assumes:** such a request needs no press, because it adds no reader.

## Today

Paths are in `runtime/core/`. An entry of `sinks` in `server.json`
(`server/src/launch/sinks.rs`), read at startup only, has these fields:

| Field | What it does | Target |
| --- | --- | --- |
| `url`, `credential_file`, `idempotency_header`, `connector` | Address, secret and protocol: `http`, `post` or `model` | stays |
| `timeout_ms`, `max_response_bytes`, `max_retries`, `idempotent` | Limits and repetition | stays, with defaults |
| `repeatable`, `space` | Whether a page may cause the request, and the only space that can use the entry | the first follows from the kind, the second goes |
| `ceiling`, `response_confidentiality`, `integrity` | Readers that the service may "be" (default: public data only), and what is added to each answer | the label of the request, and the name of the service |
| `bindings`: `plan_hash`, `effect`, `site`, `name` | One plan version and one place in it | `name` becomes the key |
| `bindings`: `grant`, `lifetime_ms`, `demand_installer` | A stored grant, the time to answer, the sponsor of page requests | lifetime is a limit, the others go |

**No deployed server can send a request.** `Outbox::authorized`
(`exec/src/outbox/mod.rs`) requires the role `writer` and a stored grant of kind
`send`, and `prepare` in `server/src/directory/application/event.rs` tests the
grant again in a rehearsal branch. Only tests and `workloads/` create such
grants. Nothing in `server/src` fills `World::embeddings` for `embed`, and only
tests call `register_harness` for `agent`. The `model` connector sends a JSON of
its own to a program on the same machine, and no such program exists.

**Where the kernel is asked.** At commit (`submit_using`) and at dispatch
(`verify`): does the label fit the ceiling? For a page, `Requests::key`
(`server/src/directory/application/demand.rs`) asks for the viewer _and_ the
sponsor. Before that, `Request::public` (`exec/src/outbox/native.rs`) refuses a
web request that is not public, `source_label` a label with a release rule, and
`exec/src/runtime/machine/operations.rs` compares the ceiling.

## Target

The smallest `server.json` with which `generateText` and `generateObject` work
in every space is what `cf init` writes and one entry:

```json
{ "listen": "127.0.0.1:8000", "data_dir": "data",
  "server": "did:key:…", "signing_seed_file": "deployment.seed",
  "services": { "model": {
    "kind": "model", "address": "http://127.0.0.1:8401/v1/chat/completions",
    "credential_file": "model.json", "models": ["small"] } } }
```

`model.json` is `{"origin":"http://127.0.0.1:8401","bearer":"TOKEN"}`. The key
is the name that the plan states for the effect. A pattern never chooses an
address: `fetch` takes a path. So only a person who follows a link and the
browser of an agent reach an address that the operator did not list, and there
it counts as everyone. The first model is the default. The connector speaks the
chat completions format of providers and gateways, over HTTPS or to the same
machine. `model_header` repeats the model for a gateway that routes by it.
`limits` changes the defaults: 60 seconds for an attempt, an hour for a request
including the time that it waits in the server, 256 KiB for an answer, no retry,
and 64 requests for each person (2a). The kinds `model`, `embed` and, for GET,
`http` are repeatable and idempotent, so a page may cause them and they survive
a restart.

`recipient` is required for `http` and `post`. `deployment` means that only the
service receives the data and that an answer depends on nothing that another
request sent. `everyone` means that others can see what arrives or read it back
later, as with every API that stores under the one account of the deployment. It
receives only what everyone may read or what a release covers.

The kernel gets one function, for the server and the harness. For a service, the
person who asks must be allowed to read the value.

```rust
pub enum Recipient { Service, Everyone }
impl LabelDictionary {
    // `Checked` and `Access` are in kernel/src/denied.rs. Plan 2 adds `Unknown`.
    pub fn may_send(&mut self, asking: &Clearance, value: &TimedLabel, to: Recipient)
        -> Checked;
}
```

With `Unknown`, nothing is sent until that space has answered.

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

**1. Services by name, no grant.** `launch/sinks.rs` becomes
`launch/services.rs`, and `Registry` finds an entry by the name of the effect
alone. `authorized` keeps `role(principal, roles).is_some_and(Role::can_write)`
and drops the grant; the second test in `prepare` goes. The sponsor of a page
request is `instance_creator`, or else the first owner. The site comes from
`Site::from_plan` for a page, and from lineage and effect for a handler. A
service is identified by a hash of its name, kind and response headers, so a new
address repeats no paid request. An operator who puts another service behind the
address gives the entry a new name, and `docs/development/cf.md` says so. All
tests of labels stay, with an empty `ceiling`. In `connectors/model.rs`,
`ModelRequest` becomes a chat completions request, with `response_format` for
`generateObject`, and `launch/services.rs` accepts `https`. The field `sinks` is
still accepted and ignored, with one line in the log. The paragraphs of
`docs/development/cf.md` on bindings and replacement maps go.

**Until ordinary data has the clause of its space,** an `everyone` service takes
requests only from a space that everybody may read: the test on
`Subject::Everyone` in `members_label` (`server/src/directory/views.rs`), as a
function of `SpaceRoles`, asked in `Requests::key`, `submit_using` and `verify`.
Otherwise nothing is sent, with the reason "not supported yet" (`unsupported`,
CALL-14). Whichever of 2a and plan 2, change 2 lands second removes this
condition. A `deployment` service needs none: a value from another space or with
declared readers has a label and is refused, and the answer stays in the space.
_Removed:_ `Binding` in `sinks.rs`, `SinkBinding`, `Registries::spaces`,
`with_space_effects`, `demand_installer`, every `grant` of a request, `sink` in
`follow/carry.rs`.

_Tests:_ a new `cf/tests/services.rs` runs `cf serve` as its own process with
exactly the two files above, and a stub at the address. Two people each install
`patterns/examples/llm` in a private space, ask, and read the answer. A reader
sees it without a second request, and an answer arrives after a restart. A
prompt that only its writer may read is not sent. In a private space, a `fetch`
with a stored text in its path sends nothing to an `everyone` service, and a
private POST to a stub that stores, declared `everyone`, is refused. In a space
that everybody may read, both arrive, unless it becomes private before the
attempt. The test opens no store and creates no grant. _A person notices:_
`generateText`, `generateObject` and `fetch` work on a server, also after an
update, for data without declared readers. +800 −1,100. Depends on nothing.

**2a. The label decides, and requests count for each person.** `may_send`
replaces `ceiling`, `fits`, the comparison in the machine, `Request::public`,
`response_confidentiality` and the refusal in `source_label`. A request keeps
its release rules, and the answer gets them. An `embed` kind fills
`World::embeddings`. `payer` and the request's principal are the person whose
page or press asked, also through a rule that their event started. For an event
that nobody sent, such as one of a clock or an import, they are the creator of
the instance, and for a run that carries out a standing instruction the person
who gave it, as statement 8 of the guide says. The sponsor and `PayerConfig` go.
So the role test in `authorized` stays for presses only: exactly those who may
read a page's request read its answer. `sent` and `reserve` in `demand.rs` and
`usage` in `exec/src/outbox/derived.rs` count by `payer`, not by label class,
and `submit_using` counts presses the same way. A request above the limit is
refused with `budget` and the detail `Limit`. A new key costs nothing, so
visitors without an entry of their own in the member list count as one person
for each space. The limit is for fairness and the operator's cost.

_Tests,_ `stock_effects.rs`: a page of a viewer who is not the creator
summarizes their private note, and only they read the answer; one person reaches
the limit with several private labels, and another is served; ten visitors with
new keys share a limit; pages of a reader work after the creator has left. _A
person notices:_ a private note can be translated, and the search by meaning in
Topics works. +700 −650. Depends on 1.

**2b. The role follows from where the answer is written.** The role test in
`authorized` goes for presses too. A press needs what `needed_role` (plan 5,
change 1) says for the fields that the receiving handler can write. _Tests,_
`stock_effects.rs`: a reader's press stores an answer in their `PerUser` field,
and with a shared field nothing is sent. _A person notices:_ somebody who may
only read can use "Explain this". +100 −50. Depends on 2a and on plan 5, change
1.

**5. The harness states services, not labels.** In `harness/`, the label
`GatewayEntry::service` goes: a gateway is a `Service`. `destinations` in
`cf-harness/src/configuration.rs` goes: the open web and sites are `Everyone`. A
tool endpoint states its `recipient` and no `spaces`. `model_destination` in
`loop/src/run.rs` and the test in `loop/src/calls.rs` call `may_send`. _Tests:_
`loop/tests/`, `cf-harness/tests/audit.rs`: private notes reach the model and no
web address, with the reason. +200 −500. Depends on 2a.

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
request within a day. +900 −1,900. Depends on 1.

## Later

**3. An answer survives an update.** Do this when a person reports a summary
that an update lost. `Response::installation` in `event.rs` accepts an answer
only for the plan that asked. It then accepts the current plan too, if that has
the receiving handler or call, by the stable identifiers of the lock, with the
same service and response type. _Tests:_ an update while a model works, with the
same and with a changed response type. _A person notices:_ a summary in progress
appears after an update. +120 −60. Depends on 1.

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

- Unknown fields stop startup, so the setting changes in three steps. Change 1
  reads `services` and still accepts `sinks`, which it ignores with one line in
  the log. The maintainer of `commonfabric/infra` adds `services` when every
  host runs change 1. The field `sinks` goes with change 2a.
- For 5 to 7, whoever runs a harness changes `configuration.json` and
  `profiles.json`. Startup names the fields. A stored request with a grant can
  still be read. No deployed `HarnessRequests` instance should have requests;
  look before 7.

## Cost

- Only a space with `has_pending` gets a dispatcher. Measure opening 1,000.
- Anybody who may read an instance can cause paid requests. Between 1 and 2a,
  all viewers of a call share `maxRequests`. The limit bounds their number, not
  their price (labs#10970). `cf.md` says so.

## Risks

| Risk | How a reviewer notices |
| --- | --- |
| An API that publishes, or that stores and returns, is declared `deployment`, and one person's private text reaches another | The field has no default. `cf.md` asks two questions: "Can anybody else see what arrives?" and "Can a later request read back what an earlier one sent?" |
| The first of 2a and plan 2, change 2 removes the condition of change 1, and an `everyone` service receives private data | The `fetch` test and the POST test of change 1 stay and fail |

## Specification

- Module 10: the table of a sink gets "Recipient" in place of "Ceiling" and
  "Response label". EFFECT-1, 2, 9, 11, 21 and 23: no grant, no binding,
  `may_send`. EFFECT-12: the person who asked, not the owner, decides about an
  uncertain request. EFFECT-29 and 53: the count for each person. EFFECT-55, 62
  and 64: the queue is part of the space instance, without a notice, and a
  session that acts for the person may cancel and remove.
- SPACE-16 and 17, LABEL-8, SEARCH-32, FOLLOW-34 and 36, AGENT-26, 39 to 41 and
  56, TOOL-13, 37, 38 and 43, and RUN-15.

**Question for CFC.** Does the rule of specs#166 for models hold for every
service that a deployment provides? Proposed for §18.3.7: "A service of the
deployment may receive what the person who asks may read. Any other recipient
counts as everyone."
