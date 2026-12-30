# What works in one space works between spaces and between servers

A person can press a button that adds an order to the bakery's list and to their
own, attach a photo, and use a list that another server stores. Each space
commits by itself, and a server can be away; nothing else differs. This carries
out statements 4, 8, 11 and 12 of the guide for every connected server. The last
section says what is missing to connect servers that do not know each other.

**Decided by the owner:**

- **Every server is a peer. A server that a person opens may speak for them, in
  their own role, at any other server.** Labels hold only on a server that
  respects them. So its operator, or somebody who broke into it, can read what
  the person can read in the spaces that a statement names.
- An answer from a server that is down counts for one day.

**Assumes:**

- A statement ends at its `until_ms`, which is never later than the end of the
  sign-in, at most 30 days (`session/chain.rs:44`). An open page signs a new
  one. So a rule that reads another server stops when its creator opens no page
  for 30 days, and then waits for a sign-in. The owner said that automated work
  should not have to wait for that. The alternative is no end date at the server
  that holds the person's Home, and a list there on which the person ends it.
  Then change 9 stores a statement without `until_ms` and `space` for that
  server only, and a rule also reaches a space that is new to it.
- The calling space commits first, and a refusal by the other space does not
  take back the rest. The pattern gets the outcome as a value and decides what
  its list shows. Otherwise change 2 stores the caller's writes with the calls,
  and a server that is away also blocks the person's own list.

## Today

Paths start in `runtime/core/server/src/` unless they name another crate.
`calls.rs` is `directory/application/event/calls.rs`.

**Calls.** `make_call` (`calls.rs`) commits a row in `outgoing_calls`.
`deliver_along` (`directory/calls.rs`) takes the turn of the called space,
`receive_call` runs the verb as an event of its own, and `settle_call`
records the outcome.

**Reads.** From another server, `peer_protocol/` sends images of exports over
`cf-peer/1`. An image counts for 15 seconds (`LEASE`, `consumer/images.rs`).
As evidence, `forwarded` (`interconnect.rs`) sends the client's signed
`open`. It names the server it was opened on and the receiver's authority, so it
counts only within one deployment and authority. It has no end.

_Build_: infrastructure is missing. _Remove_: no label requires the restriction.

| What | Where | Today | Kind |
| --- | --- | --- | --- |
| Two calls, or a call and a write | `outgoing`, `calls.rs` | Refused | build |
| Call from a rule, a response or a branch | `outgoing`, `calls.rs` | `unsupported` | build |
| Argument with a reference, file or vector | `portable`, `calls.rs` | `unsupported` | build |
| Call of an agent or a device after a restart | `limited`, `receive_call` | `unavailable` | build |
| Run of an agent that waits in its own space after the tab was closed | `RuleWriter`, `directory/routing.rs` | Refused | remove, build |
| Call to a verb that asks for a signed act | `receive_call` | `evidence` | build |
| Any call to another node or server | `hosts`, `calls.rs` | `not-found` | build |
| Handler reads a value of another server | `project_remote`, `directory/application/compose.rs` | Withheld | remove |
| Role at another server | `peer_protocol/evidence.rs` | At most `reader` | remove |
| Rows, parameters, a record with one failed field from another server | `directory/remote.rs`, `peer_protocol/stream.rs` | Nothing | build |
| File of another space on a page | `fetch_from`, `directory/files.rs` | Refused unless the reader has a role in the file's space at that moment. This check stays ([plan 16](16-groups.md#who-gets-an-answer)). Never from another server | build |
| Storing a file of another space | `change_values`, `store/src/binding/files.rs` | Refused at commit | build |
| Home on another server | `load_home`, `directory/create.rs` | `busy` for the whole page | build |
| Rule that reads another server | `rule_consumers`, `directory/routing.rs` | Never runs | build |

`server/tests/places.rs` runs the same steps on the pattern's own page, in a
second instance, in a second space, on a second node of the same deployment,
and on a server with its own key and authority. A read in either of the last
two places must open a peer stream for the pattern's space. Between servers
the test first checks the refusal to bind. It then binds on two nodes and
moves the page back to its own server before running the steps. Each
exception names the change that removes it.

| Act | Where it fails | Answer | Change |
| --- | --- | --- | --- |
| Bind the pattern to the page | Another deployment | `not-found` | 9.6 |
| Read a number, text or selection | Another deployment | `not-found` | 9.6 |
| Call a verb, even as owner | Both peer cases | `not-found` | 9.7 |
| Read a list | Another node of one deployment | `not-found` | 9.8 |
| Read a list | Another deployment | `not-found` | 9.6, 9.8 |
| Wake a rule with a change to its source | Both peer cases | No value | 9.8, 9.9 |
| Wake a rule from another instance in its space | One space | No value | 9.12 |
| See why the called handler failed | One space | `policy` | 1.3 |
| See why a value is hidden | All five places | `not-found` | 1.5 |
| Read while the peer is away | Both peer cases | `not-found` | 1.5 |
| Store a change from a rule's source | Two spaces on one node | `policy` | 2.5 |
| Draw a page inside another | Two spaces on one node | Page missing | 12.3 |
| Draw a page inside another | Both peer cases | Page missing | 12.6 |

The inventory above also covers paths outside the five tests.

## Target

**One mechanism for calls.** A call is an event of its own in the called space,
run by `run_event` (plan 5) with the checks of a direct call. Within one space
it joins the caller's commit. Otherwise it goes through `outgoing_calls`, and
only `deliver_along` knows whether the next step is a turn or a message. A call
carries the person's statement, the verb, the arguments with their labels, the
key of the retry, the signed acts for the called space, and the count of steps,
but not the caller's instance or space.

**One mechanism for reads.** Pages, handlers, rules and agents read exports with
their labels, from a local cut or from an image. A handler or a rule stores what
it reads, so it takes only an image renewed within `LEASE`. Otherwise it asks
again, waits five seconds at most (XSPACE-66), and then answers "unavailable". A
page shows an older image with its time.

| Step | What is stored | What the person sees |
| --- | --- | --- |
| 1. The handler runs | Its writes and a row for each call, in one commit. If a check here fails, nothing is stored or sent | Their own list changes. The button is ready again, and the order reads "Waiting for the bakery" |
| 2. Each call runs | One commit in each space. Calls to one space run in the order of the handler, the second also if the first is refused. Spaces do not wait for each other | The bakery's list changes |
| 3. An answer arrives | The receipt of that call | "Ordered", or "The bakery: closed today" |
| A server is away | The row waits, for one day | "Waiting for the bakery's server". The rest of the page works |
| The day has passed | The receipt says `expired` | "We don't know whether the bakery got this", or "Nothing was sent" if no attempt was made |

The state is data of the caller. A call in a handler returns a receipt with
`pending`, `error` and `result`, as `once` does in a view. The handler can store
it: `orders.push({ cake, sent: bakery.order({ cake }) })`. If a handler ignores
the receipt, the pressed control shows a refusal, as today.

**Who asks.** One statement replaces both forms of `ViewerEvidence`:

```rust
/// Signed by the key of the session.
struct CarriedSession {
    signed_in: MlDsa65Did,       // every delegation names this server
    through: MlDsa65Did,         // the server that presents it
    at: MlDsa65Did,              // the server that receives it
    space: Option<SpaceId>,      // none only where `at` is `signed_in`
    until_ms: u64,
    signer: SignedBy,            // the key, its delegations, the signature
}
```

The receiver checks that `at` is its own key, that `space` is the space that is
opened, that the connection has proved the key `through`, and that every
delegation names `signed_in` and ends no earlier than `until_ms`. It then opens
an ordinary session with the person's own role. If the bakery's page reads a
third server, `through` is the bakery's server. A page opens no session at
another server. Its own server passes on what it sends there, also for an
instance of another server that the page shows (plan 12, change 6).

**What was pressed.** The statement is no evidence of a press. A press on the
caller's page counts for that page and is not forwarded with a call. A press in
a part counts for the instance of the part, and goes to its server with the
event (plan 12, change 6). An act that changes who may use a space ("Invite Ben
to Family as editor") is signed by itself, as the `SignedAct` of plan 10: the
act, the space, the event and an end. `outgoing` adds it only to calls into the
space that it names. That space checks the signature with the same key, compares
the change with the act, and records the act as used. A server in between can
withhold it, but cannot use it for another space, person or role, or twice.

## The decision about servers

One function answers it, on the server that gives a value or runs a call:

```rust
/// May this server talk to `server` at all? The operator's block list.
fn admits_server(server: &MlDsa65Did) -> bool;
```

This is the decision about a whole server (statement 4 of the guide). It is
asked before a value is sent to any server and before a call from one is run,
also for servers of the same operator. Nodes of one deployment have one key and
are one server. No other code compares servers. The answer is yes, unless the
operator blocked the server.

**What limits the damage:**

- The statement names both servers and one space. So a server that kept Ana's
  statements reaches only the spaces that Ana used through it. The client signs
  all that a page needs at once, without a question. The one cost: if a rule or
  an agent reaches a new space while no page is open, it waits until the person
  returns. With a statement for a whole server, it waits only for a new server.
- It ends with the sign-in. The server that gives the value tests it at each
  renewal and each call. Signing out ends it earlier only if the first server
  passes that on.
- [Later](#later), that server records every use, and the person can stop one.

## Changes

Tests are in `server/tests/`. Sizes are estimates. Change 10 can start now, and 3a
after labs#11154 and labs#11168.

| Change | Needs | Lines | Tests | A person notices |
| --- | --- | --- | --- | --- |
| 2. Several calls, and calls with writes | Change 4a of plan 5; signed acts: change 2 of plan 10 | +600, −250 | `support/cross_space_verbs.rs`: two boards and a write, the second refuses; a restart after each step; the same event twice; after stops at random, each call has one receipt; a person without access to the second board learns only "not found"; an act for one space is refused in another | "Order" fills both lists |
| 3a. Work that waits in its own space | labs#11154, labs#11168 | +250, −150 | 200 new rows with an `agent` call each: the tab closes, or the server restarts, and all runs start; the same in the session of an agent, whose runs keep its limits; the person unlinks the device in between, and all runs still start; the delegation of the agent is revoked or ends in between, and the calls that wait read as `session`; the person loses access, and they read as `role` | A long list gets done with no page open |
| 3b. Calls that no open page makes | 2, 3a | +300, −200 | A waiting call by an agent runs after a restart, and is refused if the delegation was revoked; a waiting call continues when only the calling space opens, when only the called one does, and when that one is a Home; a rule calls a board once | A reminder reaches the family list |
| 4. References and vectors as arguments | 2 | +300, −80 | A reference that returns equals the original; a person without access to the target sees "not found" there | A page can be shared by a button |
| 5. Files | 2, changes 4 and 8 of plan 3 | +450 | Ana posts a photo from Home to a group, and Ben, who has no access to that Home, sees it; a photo that is not released is refused; Ben copies two photos from the group into Home and leaves the group: the one that only Ben may read opens, and the ordinary one reads "Not shown to you" | Attaching works |
| 6. The statement and the decision | The ruling below, changes 1 to 4 of plan 2; the router, in another repository, changes first | +400, −300 | `peer_protocol.rs`: another receiver, presenter or space, an ended statement and a changed byte are refused with equal bytes; an owner has an owner's role | nothing yet |
| 7. Calls to another server | 2, 6 | +650, −100 | The connection ends before the call, the answer and the settlement; the space moves in between; a server sends a signed act a second time, and is refused | Ordering from a bakery on another server works |
| 8. Complete reads | 6, plan 1, changes 7 and 8 of plan 5 | +650, −400 | The reading rows of the first table; a removed reader sees nothing after the renewal; a handler does not store a value older than `LEASE` | Totals and photos work with a list on another server |
| 9. Rules that read another server | 8, labs#11112 | +300, −150 | The source changes while nobody is there; a restart in between; the creator loses access, and nothing runs | A rule runs while they are away |
| 10. Remove the unused part of the old protocol | nothing | +50, −9,000 with tests | The tests of following stay green | nothing |
| 11. A handler creates a space | 2, change 3 of plan 10 | +300, −1,000 | "New room" makes the room, invites Ben and lists the room; a restart after each step makes one room | One press instead of a dialog with seven steps |
| 12. Rules that read another instance of their space | labs#11112 | +100 | The rule of `OneSpace` in `places.rs`, with the page open and with nobody there | A rule runs when the list that it reads changes |

2. `run_event` returns `Vec<Outgoing>`. `outgoing_calls` gets an `ordinal`, also
   in its unique key. A called verb may call on; the count of steps (VIEW-70)
   ends a circle. Receipts stay for two days, because the clocks of two servers
   differ. Changes to the tab still wait for the answers (`Edits`,
   `calls.rs:71`), so a refused text is not lost. A stored value that the
   handler passes to another space keeps the limits of its own space until
   change 8 of plan 3, so people over there who are not in both read "Not shown
   to you" in its place. Typed text arrives as before.
3. _3a._ An event that waits in its own space runs without a connection: an
   `agent` run, the event of a `once` for one person, the answer of a connector.
   What makes the event due and the person that it runs as stay as they are: a
   `once` for one person runs as that person, and only their own act or first
   read makes it due. New is that the server runs it in a session of its own,
   like the one that it has for the creator of an instance (VIEW-90). When
   labs#10985 has merged, the handler can also read the members of another
   instance in that session. What the session may do depends on who acted:
   - _A tab on the person's own device_ has no limits (`Peer::has_limits` in
     labs#11154). `RuleWriter::new` counts it as limited, because it has a
     chain. The work belongs to the person and not to the device. So nothing
     about the device is stored, and the event needs only the person's access
     when it runs, as a call into another space does (XSPACE-70). It also runs
     if the person has unlinked the device since.
   - _A session with limits,_ for example that of an agent, or one that also
     reads for somebody else (`has_read_grant`): the server stores its signed
     `open` with the event, and the public keys that the connection had
     presented before. When the event runs, `reopened` verifies the chain again
     and gives the new session the same limits. A delegation that ended or was
     revoked refuses the event with the reason `session`. If nobody can say
     whether it was revoked, the event waits.

   An act of an agent also keeps the request that its run carries out, so the
   count of steps (VIEW-70) goes on from there and does not start again. Agents
   that start each other then stop at the limit. This is an exception that
   VIEW-70 and VIEW-90 have to state with the code: the answer of a model or a
   service still starts the count again, and what an agent does or records does
   not. A waiting event keeps the request and the count beside what this change
   stores.

   Before change 1 of plan 1, these reasons read `unavailable`, and `policy` for
   a person without access. The stored `open` is no credential, because its
   signature covers the nonces of one connection. XSPACE-70 and VIEW-90 change
   with the code.

   _3b._ `outgoing` accepts every `Input`. A rule's call runs as the creator of
   its instance, and a merge sends the calls of a branch. `Call` stores what 3a
   stores, and `receive_call` uses `reopened`. Opening either space, for
   whatever reason, continues the calls that wait there. Remove `makers` and
   `limited`.
4. A translation replaces `portable`: a handle becomes `ExternalInstance`, and
   in its own space a handle again. A reference to a row stays "not supported
   yet", because it names a relation of the caller's plan.
5. Before `receive_call`, `deliver_along` copies the bytes into the called space
   (`store_file`), and the stored `BlobRef` names that space. A handler that
   stores a file which it read from another space does the same, in place of the
   refusal. `fetch_from` keeps asking for a role in the space that holds the
   bytes, because a space answers only its members
   ([plan 16](16-groups.md#who-gets-an-answer)). The label of the value decides
   beside it.
6. The server asks the client for the statements that an evaluation lacks.
   Inside one deployment the signed `open` is enough. Add `admits_server`.
   Remove `capped_at_reader`, `ReadRole`, `ForwardedSession` and
   `SignedReadProof`.
7. `cf-peer/1` gets messages for calls, answers and files, on a stream of their
   own. `deliver_along` sends the call where it now takes the turn. Remove
   `hosts`: a space that no server is known to have is "not found", any other
   waits.
8. Remove `Pass::display` and the withheld instances. Rows go with a label each,
   a record states each failed field, and `Watch` accepts arguments. Three more
   things that open on one server are missing from another. An output that the
   source calls `Separate`, because a watch of its own reads it, is shown as
   refused, since the page's server never sends that watch (`declaring` in
   `application/exports.rs`, `received` in `peer_protocol/consumer/link.rs`). A
   page that reads the members of an instance's space gets nothing of the
   instance, because an image has no members (`members: None` in
   `directory/remote.rs`). An instance whose existence has a limit is missing
   for every reader (`visible` in `exports.rs`, `existence_label` in
   `peer_protocol/stream.rs`). The image carries the label, the members where
   the reader may see them, and the consumer sends the second watch. An image
   that cannot be renewed stays on the page for one day; one whose renewal is
   refused goes at once. `load_home` delays only what needs a Home on another
   server. labs#11186 did this for a Home on the same server that cannot open: a
   wish from it reads as on its way (`Unavailable::Closed`), and an event that
   reads it is answered `busy` (`home_closed_for_ms` in `dispatch`, and
   `Live::before_admission`). Use the same two ways.
9. `rule_sources` keeps sources on other servers, and `remote_changed`
   (`directory/remote.rs:627`) evaluates the rule with the creator's statement.
   When that ends, the creator sees "Sign in to continue". A rule on one server
   needs no statement (`application/event/issues.rs:662`) and goes on.
10. Following needs only the releases and their source from `peers/`. First
    decide about `peers/client.rs` and `peers/node.rs`, which also use the
    leases, stages and subscriptions of `exec/src/remote/` and
    `exec/src/mirror/`: delete each file if following does not need it, or move
    what it uses to `peers/`, together with `Failure`, `Missing`, `Key` and
    `Outcome`. Then delete `directory/federation.rs`, `exec/src/remote/`,
    `exec/src/mirror/`, `exec/src/across/read.rs`, in `peers/` the files
    `membership`, `topology`, `watch`, `proxy` and `federation`, `RuleWatch` in
    `directory/catalog.rs`, their arms in `follow/exchange.rs`, the fence check
    (`application/event.rs:3418`), and their tests
    `server/tests/two_servers.rs`, `d51_cross_server.rs` and
    `exec/tests/remote_mirror.rs`.
11. `createSpace(root)` replaces the steps in `lib-shell/src/row/space-run.ts`
    and `shell/src/row/space-act.ts`. It signs the genesis with a new key, which
    it discards, and returns the reference. The genesis is the first row for the
    new space in `outgoing_calls`, so later calls wait for it, and a repeated
    `create` changes nothing (SPACE-7). It needs no press, because nobody else
    gets access.
12. Today a rule that reads another instance of its space does not run when that
    instance changes. It runs at the next event in its own instance. With this
    change, a commit runs the rules of every instance in the space that read
    what it changed, as labs#11112 does for an instance of another space. The
    exception for `OneSpace` in `places.rs` goes.

## Stored data, clients and cost

- Waiting rows of `outgoing_calls` count as ordinal 0 when 2 is installed. A
  server delivers them before it installs 3, or ends them. An open page needs a
  reload after 6, and all servers need 6 before a client does.
- A call into another space takes three commits, as now, and a further call adds
  none in the caller. Another server adds one round trip. Measure both with 25
  ms of delay (T-XSPACE-12), and the processor time.

## Risks

- _A server that somebody broke into_ can read and call as each person who has a
  statement there, in the spaces that the statements name. While a person has
  its page open, it delivers the script that uses the session's key. So it can
  sign statements, presses and acts for all that the sign-in covers. Only a
  narrower sign-in limits that.
- _Double orders._ The button is ready while the bakery's server is away. The
  page has to show the waiting order, or a person presses again.

## Specification

- `12`: replace XSPACE-67 to 70 by the table of steps, and XSPACE-17 by
  `CarriedSession`. In XSPACE-66 a handler reads images. Remove XSPACE-20, 33 to
  36 and 62 to 64.
- `10`: EFFECT-56: storing a file of another space copies its bytes, and is not
  refused. EFFECT-59 keeps the role in the space that holds the bytes. `20`,
  CALL-8: an event settles with its own commit, and each call has a receipt.
  `21`, SPACE-4: a handler can create a space.
- `22`, IDENT-30: "A session also counts at another server if every delegation
  names the server where the person signed in, and the session's key signed a
  statement that names the receiving server and who presents it."
- **CFC ruling needed** (module 12, "A viewer's proof presented by a consumer
  server"): "Such a statement is evidence of the acting principal. It carries
  the session's limits and no evidence of an intent."

## Later

**A list of uses** (about +250), when a person asks what happened with their
sign-in. The server that gives a value records each use. The person sees
"friend.example read this for you, today 14:05" and "Stop" there, and in Home,
which reads the records like any export.

## Not in this plan: servers that do not know each other

A link to a board on such a server reads "not supported yet" and opens that
server's own page. Missing are: the authority under which a reference arrived,
stored as a hint (ADDR-5 changes); a connector in `bin/cf start` that reads the
server description there (CONN-3); and a proof of which server holds a space,
because otherwise any server could claim that somebody is a member. The genesis
names no server and its key is discarded (SPACE-1), so an owner has to sign
that. Then following uses the same connection, and the rest of `peers/` goes.
