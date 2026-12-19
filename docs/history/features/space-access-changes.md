---
status: historical
created: 2026-09-30
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# Changing a space's access list from a handler

`grantSpaceAccess(target, principal, level)` and
`revokeSpaceAccess(target, principal)` let a handler change who may reach a
space: the first sets `principal`'s entry in the space's access list to exactly
`level` (`"READ"`, `"WRITE"` or `"OWNER"`), raising or lowering it, and the
second removes the entry. They are what a pattern such as a chat room uses to
add or remove a member once the space exists. They work in a handler a client
runs and in one the serving loop runs. The implementation is
`runtime/runner/src/builder/space-access-change.ts`. A client's change ends in
`writeAcl()` in `runtime/runner/src/acl-manager.ts`, the same write
`ACLManager` and `cf acl` go through, and a served change ends in the memory
server's `commitServedAclChange()`. Both apply the staged changes to the list
through `applyAccessListChanges()`, beside `writeAcl()`, and so does
`ACLManager.change()`, which makes the same changes from host code with no
handler and no gesture, held to every rule below that the list decides or that
names the actor, the space or the principal. A refusal there throws an
`AccessChangeRefusedError`, whose `code` names it: `home-space`,
`principal-invalid`, `space-entry`, `actor-entry`, `not-owner` or
`no-concrete-owner`.

`target` names the space the way it does for `spaceAccess(target)`, described
in [`space-access.md`](space-access.md): a cell, or a value read through one,
stands for the space its value lives in, after following any links it holds.

## What a grant exposes

Adding a member changes no value's label, so a grant exposes to the grantee
everything the space already holds, not only what is written after it. A
revoke narrows who may read the space from then on, and takes back nothing the
revoked principal has already read.

## Who may change the list

The call acts for the event's actor, `Runtime.actingPrincipalFor()`, the same
principal `currentPrincipal()` returns. Nothing in the event's payload chooses
it, and it is not an argument.

Every refusal throws, from the call or from the commit that follows the
handler body. A refusal at the commit, and a refusal at the call that the
handler lets escape, drop the handler's whole transaction. A refusal at the
call is an ordinary exception, though, and a handler may catch it; the call
throws before it stages anything, so a caught refusal leaves nothing staged
for that call, and the handler's other writes commit as usual.

| Refused | Where |
| --- | --- |
| A call anywhere but a handler: a pattern body, a `computed()`, a `lift()` | the call |
| An event that is not a trusted gesture | the call |
| A `target` that is not a cell | the call |
| A `target` in the actor's own Home space | the call, and the commit, which a served run's seal decides too |
| A `principal` that is not a DID in DID Core syntax, `"*"` among them | the call, and the commit, which a served run's seal decides too |
| The space's own DID, or the actor, as `principal` | the call, and the commit, which a served run's seal decides too |
| An actor without `OWNER` in the space | the call when the runtime holds the list, and always the commit, which a served run's seal decides too |
| A change leaving the list with no concrete `OWNER` | the call when the runtime holds the list, and always the commit, which a served run's seal decides too |
| A served change for an event its actor did not fire, or by a run delivering no durable stream entry | the seal |

A `target` in the actor's own Home space is refused. A Home space's DID is its
user's own, so the check is that the space is not the actor's DID. Home holds
everything a user keeps, and a pattern running there could otherwise expose
all of it to a stranger with one click. The refusal closes that case and no
other: every other space the actor holds `OWNER` in stays reachable, including
spaces they created from the shell or that another pattern created, and there
the trusted gesture is the only bar between a pattern and the space's list.
Limiting the calls to spaces the calling pattern itself created is not built.

A service DID or a delegating DID is not refused as `principal`. The memory
server's configuration names both (`acl.serviceDids` and `acl.delegatingDids`,
set from toolshed's environment), and behind the memory router
`acl.isDelegatingPeer` adds each toolshed identity the router's directory
lists to the delegating class. Nothing hands any of these to a runtime, so a
runtime cannot tell one from any other DID. A service DID already holds
`OWNER` in every space at the memory server, so an entry for one adds nothing
there. A delegating DID, the identity a toolshed's serving runtime presents,
holds nothing of its own; what an entry granting one would let a serving
runtime do directly, outside the delegated carriage its served writes go
through, is not settled, and a refusal at the memory server of an access list
that names either kind is the way to close it.

The trusted gesture is the renderer-trust mark on an event a person caused on
a trusted surface: a DOM event on a pattern's rendered surface, which the
renderer marks, or an action on a control a native host draws itself, which
the host marks through `bindNativeUiControl()` or `sendReviewed()`
([host embedding, §10](host-embedding.md#10-native-reviewed-controls)). It is
the test `commitSnapshotShare()` and `commitCustodySeal()` apply without their
match on which surface. The runner records it on the handler's frame when the
run starts, from the event object that carries the mark. A handler that sends
its event on to another stream does not pass the mark along, so the handler it
reaches cannot change a list. The check does not follow the CFC enforcement
dial: it holds in every mode.

A gesture shows that a person acted on a trusted surface, not what the
pattern did with the act, since the principal and the level are the
pattern's. A pattern with a button can grant someone its data on the next
click, which is the same ceiling every write gated on a trusted gesture has.

The runtime's checks guard against pattern code. The memory server in
`enforce` mode is the gate against everything else: it admits a change to an
access list only from a principal holding `OWNER` there, but for a member
removing its own entry and nothing else, and only a list that keeps a concrete
`OWNER`. On a client that principal is the session's, which is the user, so a
modified client can change the list only as its user could through any other
tool. A serving runtime's wave commits reach the store without that check, so
the serving loop refuses any run that writes an access list directly, in every
mode
([`serving-loop.md` §3d](../specs/server-side-execution/v2/serving-loop.md#3d-transactions-the-action-tx-seals-into-the-wave)).
A served handler's call reaches the list only through the memory server, which
admits the change by the same check with the event's actor as the principal;
[Serving runtimes](#serving-runtimes) below has the path.

Neither call may name the actor, so the actor keeps `OWNER` through any change
they make, and neither call is a way to leave a space. The last-`OWNER` check
therefore bites only where the actor holds `OWNER` through the list's `"*"`
entry, and the change would remove or lower the only concrete `OWNER`.

## How the change commits

The memory server admits a change to an access list only as a commit's single
operation, a whole-document `set` of the list (INV-12 in
`docs/history/specs/memory-v2/09-invariants.md`). A handler also writes its own data,
so the change cannot share its commit. On a client it goes in two, in order:

1. The call checks what it can and stages the change on the handler's frame.
   When the runtime holds the space's list, it checks the actor's `OWNER` and
   the surviving concrete `OWNER` too, so the refusal throws from the call where
   the handler could catch it. The call reads the list outside the handler's
   transaction, so the handler's own commit does not conflict with the
   access-list commit. It does not decide whether the change is a no-op,
   since the list this runtime holds may be behind the memory server's.
2. After the handler body returns, the runner commits each space's staged
   changes, applied in call order, as one commit per space. The commit loads
   the list, catches up with the memory server (a round trip that returns
   once every update the server had sent is applied), and reads the list in
   its own transaction, so its checks and its no-op decision run against the
   server's list as of then. A concurrent change after that makes the commit
   conflict rather than be overwritten.
3. The handler's own transaction then commits, as it would have without the
   change.

A conflict at the second step aborts the handler's transaction and runs the
handler again, which stages its change against the list as it now stands. Any
other failure there fails the handler run. Nothing retries in a loop of its
own.

A grant of the level a principal already holds, or a revoke of an entry that
is not there, changes nothing and sends nothing. So a handler run again for
the same event, whether by a conflict or by redelivery, converges on the same
list.

The access-list commit lands first because the actor keeps access through it:
nothing in it can cost the handler the right to write its own data. The order
leaves one gap. If the handler's own commit then fails, or the process stops
between the two, the list has changed and the handler's records have not, so
a member may be admitted before the pattern's records say so. Running the
handler again for the same event repairs it, since the change is then a no-op.
A handler that changes two spaces' lists commits them one after the other, and
a failure on the second leaves the first in place.

## Serving runtimes

A handler the serving loop runs makes the same calls, under the same checks at
the call: the actor is the event's, from the `firedAt` the memory server
stamped on its entry, and the trusted gesture is the mark the firing runtime
attested on that entry. What differs is where the change commits. A serving
runtime's writes reach the store through the serving loop's wave, which commits
engine-direct, past the memory server's check of a session's commit, so the
change goes through the memory server instead:

1. After the handler body returns, the staged changes ride the handler's
   transaction into the wave rather than committing.
2. When the transaction seals into the wave, the memory server decides each
   space's changes against the list it holds (`checkServedAclChange()`). It
   applies them in call order, as a client's commit does, and admits the result
   as it admits a session's commit of the list, with the event's actor as the
   principal: INV-12's shape, the genesis rule, and `OWNER` for the actor but
   for a member removing its own entry, on the same `acl.mode` dial. It also
   requires that the run delivers a durable stream entry, that the entry was
   fired by the actor, and that the grant the run carries,
   `event-consequence:<eventId>`, names that entry. A refusal fails the run
   alone, before any of its writes reach the wave, and the entry carries the
   error, so the stream moves on.
3. When the wave commits, each surviving run's changes commit first, ahead of
   every batch carrying a run's writes or the events it sends to other spaces.
   Each space's changes are one authored commit of the list, made under the
   run's delegated carriage (the event's actor and the grant), with the serving
   loop's session as its envelope (`commitServedAclChange()`), and checked again
   there: on the host's own memory server, or, where the host has a route to
   each space's owner and the space is not the home, on that owner
   ([owner routing](../specs/server-side-execution/v2/serving-loop.md#2-the-lease-single-deriver-operationally)).

So a member a served handler adds is in the list before anything the handler
sent on reaches its target, which is what a target checking the sender's access
needs. A change the seal admitted and the commit refuses, because the list
changed in between, requeues the run's event, and its replay is decided against
the list as it then stands. Where the change commits on the space's owner, the
owner decides it against its own store, so its refusal on any admission ground,
the actor's level there included, requeues the event the same way, and so does a
failure to reach the owner at all, until the owner answers. The one refusal that
requeues nothing is of a change to the serving space's own list because that
space is deleted: the wave aborts, and the tenure ends for good, as it does when
the home commit is refused for the deletion
([a deleted space](../specs/server-side-execution/v2/serving-loop.md#a-deleted-space)).
A change that landed stands whatever the wave does after it, as on a client: a
replay of the event finds nothing left to change and sends nothing, which is
also what a replay finds when the owner applied the change and its answer was
lost.

A client runs a served event's handler as well, as its speculative echo. The
echo checks and stages the change like any run, and commits nothing: the
served run makes the change, and an echo commits only its event.
