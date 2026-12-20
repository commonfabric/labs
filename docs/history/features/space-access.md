---
status: historical
created: 2026-09-30
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# A principal's own access to a space

`spaceAccess(target)` tells pattern code what the principal it runs for may do
in a space: `"OWNER"`, `"WRITE"`, `"READ"`, or `"none"`, and `undefined` while
that is not known. It is what a pattern consults to decide what to offer a
person, such as whether to show the controls only an owner can use, or whether
a room it lists is one they belong to. The implementation is
`runtime/runner/src/builder/space-access.ts`, which also holds
`spaceMembers(target)`, the principals that space's access list names,
described [below](#a-spaces-members), and `spaceOf(target)`, the DID of that
same space, described [below](#the-spaces-own-did), with `spaceOfLink(target)`
beside it, and `spaceDeleted(target)`,
whether that space is deleted, described [below](#a-deleted-space).

The answer is advisory. A memory server in `enforce` mode, which is toolshed's
default (`MEMORY_ACL_MODE`), checks every read and write against the space's
access list whatever a pattern decided, so a pattern that offers a control on
the strength of this answer has not granted anything. In `observe` mode the
server only logs an ordinary shortfall, and in `off` mode, the memory server's
own default when it is constructed without a mode, it checks nothing. A
[deleted space](#a-deleted-space) is the exception: it is refused in every
mode.

## Where the level comes from

The level is the principal's membership as the space's access list states it:
the principal's entry in the list (the document `of:<space DID>`), else the
list's `"*"` entry. A space's own DID is no exception, and holds only what the
list grants it. `spaceReaderRole()` in
`runtime/runner/src/cfc/space-membership.ts` makes that decision, and it is the
same function the render membership lookup uses, so a pattern and the renderer
read one list the same way, and the same way the memory server resolves a listed
principal.

It is the access-list view, not the whole of what the memory server decides. The
server also grants `OWNER` to any configured service DID
(`MEMORY_SERVICE_DIDS`), and admits any authenticated principal to a space with
no access list for compatibility. Neither is membership. The first never arises
here, because the principal `spaceAccess(target)` asks about is always a user,
never the service, even on a serving runtime. The second is covered below.

`target` picks the space, and it is required: a call about the space the
calling code runs in passes a cell that lives there, so every call names the
space it asks about. A cell, or a value read through one, stands for the space
its value lives in, after following any links it holds, so a reference to a
piece in another space returns the level in that piece's space. A call with no
argument at all throws; the declared type refuses one as well.

## Who the principal is

| Where the call runs | Principal |
| --- | --- |
| A reactive computation (`computed()`, `lift()`) | the principal demanding the value, `Runtime.homeSpacePrincipalFor()` |
| A handler | the event's actor, `Runtime.actingPrincipalFor()` |
| A pattern body | none: the call throws |

A pattern body builds one graph that every viewer shares, so any value it baked
in would be one person's. A handler's actor is not always the principal a
computation would name: a handler running on one user's instance, fired by
another user, acts for the second.

A call in a computation narrows the computation's read scope to `user` before
it returns, on every runtime and whether or not there is a principal. The
answer differs by who asks, so its value has to live in a per-user instance; at
`space` scope, two users viewing the same piece would write their own answers
into one shared slot. `spaceAccess(target)` narrows the scope itself rather than
leaving it to how the principal was found.

The narrowing carries downstream. A computation that reads only the value of
one calling `spaceAccess(target)`, and never calls it itself, reads a per-user
document, so its own read scope is `user` as well and its value lands in a
per-user instance too. That holds on a client, and on a serving runtime, where
two principals demanding the same derived value each get their own.

## Another principal's level

`spaceAccessOf(target, principal)` returns `principal`'s level, where
`spaceAccess(target)` returns the caller's own, read from the same access list
the same way. It is a function of its own because the two answers differ in
kind: the caller's own depends on who is asking, and narrows a computation to
a per-user value; another principal's does not. A
handler that must know whether the principal a label names still belongs to
the space asks this: the Loom root lets an OWNER remove a panel whose attested
adder the list grants nothing. The answer does not depend on who is asking, so
a call in a computation leaves the computation's read scope as it was, and the
memory server's refusal of this runtime's session, which says something only
about the caller's own principal, does not enter into it: the list alone
decides, and `undefined` means it has not arrived. The exception is the refusal
of a [deleted space](#a-deleted-space), which says something about every
principal, and is `"none"`. A `principal` that is not a well-formed DID throws;
`*` is not a principal.

## A space's members

`spaceMembers(target)` returns the principals the access list of `target`'s
space names, each with the level its entry grants, as an object whose
`principals` maps each principal's DID to its level. It is what a pattern reads
to list a space's members, rather than keeping a list of its own. It lists
principals, not people: pairing a member with the profiles they joined with is
the join [below](#pairing-members-with-their-profiles), over the participants
the space's root lists.

The list's `"*"` entry is not a member. It admits whoever the list does not
name, and names no one, so it is reported apart, as `anyone`, and is absent
when the list has no such entry. A reader can then tell whether the space is
open only to its members or to anyone with its address. A configured service
DID holds `OWNER` without an entry and is not listed, and the space's own DID
is listed only where the list names it.

Only a principal the list grants access gets the list: the caller, found as
[above](#who-the-principal-is), whether through its own entry or through
`"*"`. Anyone else gets `undefined`, as does every call for which
`spaceAccess(target)` returns `undefined`, so the result is never an empty
list, and a reader can show "not known yet" rather than "nobody". It tells a
member nothing a member could not already read, since the memory server serves
the whole list to anyone holding `READ`. On a serving runtime, which reads
every space as its owner, the check on the caller is what keeps a non-member's
demand from reading it. On a client, a runtime the memory server has refused
the space gets `undefined`.

The answer depends on who asks, so a call in a computation narrows its read
scope to `user`, as `spaceAccess(target)` does, and its value lives in a
per-user instance. It reads the list the same way, so a grant, a revoke, a
refusal, or a readmission runs the computation again, as
[below](#keeping-the-answer-current) describes. The result carries no label. It
reads nothing but the access list, so a computation that calls it in a space
and reads nothing from another can write what it returns into that space.

### Pairing members with their profiles

`joinSpaceMembers(roster, list, ownerOf, keyOf)` joins a member list with a
roster: one member for each principal `list` names, sorted by DID, with its
level and the profiles on `roster` whose owner, as `ownerOf` returns it, is that
principal, each once by `keyOf`, in the order `roster` first lists them. A
member with none of their own there has none. `anyone` adds no member, a profile
with no owner, or with one the list does not name, counts toward no one, and the
result is `undefined` while `list` is. Pattern code passes `profileOwnerOf` and
`equalsKey`, so a profile counts toward a member exactly when it counts as
theirs anywhere else. The join reads nothing itself, so it can be called
wherever its two functions can.

A host joins the same way, from `@commonfabric/runner`, with no frame:
`spaceMemberListAt(runtime, tx, space)` reads the list `spaceMembers(target)`
returns, through `tx`, and `spaceMembersAt(runtime, tx, space, roster)` joins it
with `roster` by `profileOwnerAt()` and the profiles' links. The host loads
each profile on `roster` and the documents its name links through before
calling `spaceMembersAt()`, for example with `loadProfileOwnerDocuments()`; a
profile that is not loaded counts toward no one. The host's reader
checks no principal: who sees the list is the host's to decide. It returns
`undefined` where there is no list to read: one not arrived, none at all, one
that is not a well-formed list, and a space refused as deleted. On a client it
also returns `undefined` for a space the memory server has refused the
runtime's session, while a serving runtime, which reads every space as its
owner, still reads the list then.

## `"none"` and `undefined`

| Answer | When |
| --- | --- |
| a level | the access list grants the principal one |
| `"none"` | the list grants the principal nothing, or, on a client, the memory server has refused the runtime the space for good, or, on any runtime, has refused it as deleted |
| `undefined` | the list has not arrived, the space has no list, the run has no principal, or `target` was passed as `undefined` |

`undefined` is never a guess. A space with no access list is one the memory
server opens to any authenticated principal for compatibility, but that grant
is not membership: `spaceReaderRole()` returns no role for it, and neither does
the render membership lookup, so `spaceAccess(target)` agrees with both and
returns `undefined`.

A `target` of `undefined` is a target not known yet, and returns `undefined`. A
computation that takes its target by value, rather than as a cell, reads
`undefined` for it while the value it names cannot be read, which is exactly
when the target's space is one the principal may not belong to. Were that
`undefined` read as "the calling code's own space", it would report a level in
the wrong space, typically one where the principal holds `OWNER`.

The refusal counts only on a client, where the session the memory server
refused is the principal's own. A serving runtime reads every space as that
space's owner, so its session says nothing about the principal whose level it
returns, and there the access list alone decides. Two principals demanding the
same computation on a serving runtime get their own levels. The refusal of a
[deleted space](#a-deleted-space) counts on a serving runtime too, whatever its
replica kept of the list, since deletion ends the space for every principal.

## Keeping the answer current

A computation that calls `spaceAccess(target)` reads the access list through its
transaction, so a grant or revoke that reaches the replica runs it again like
any other read.

An admission to a space with no access list delivers no document either, but
it leaves the answer where it was: `undefined` is the answer for a list that
has not arrived and for a space with none alike, so there is nothing to run the
computation again for. That is where `spaceAccess(target)` and
`spaceDeleted(target)` differ, since the latter's answer goes from `undefined`
to `false` on the same admission, and only the latter waits for the notice of
an open's answer ([below](#a-deleted-space)).

A refusal changes no document the computation has read, and neither does a
readmission, so the call also registers the running action with the storage
manager's access-change observer (`subscribeSpaceAccessChange()`), which
runs it again through `Scheduler.invalidateAction()` when the verdict changes.
Each registration lasts until the next change for that space, or until the
scheduler unsubscribes the action; a run that still asks registers again. The
runtime owns that registration (`Runtime.spaceAccessWatch`, a `SpaceAccessWatch`
in `runtime/runner/src/space-access-watch.ts`) and cancels its subscription
when it is disposed, so a storage manager that outlives the runtime keeps no
hold on it.

A client does not ask the memory server again about a space it was refused on
its own, since the refusal turns on an access list it cannot read. It asks again
with `retrySpaceAccess(space)`, on `Runtime` or, across the worker boundary, on
`RuntimeClient`, when it has word that the principal has been granted access.
The memory server sends that word itself where it can: when an access-list
change gives the principal `READ` in a space it refused the principal on a
connection where both peers advertised `admissionNotice`, it sends that
connection `session/admissible`, and the storage manager answers with the retry,
which the server may still refuse. The connection has to be open still for that:
a shared connection, or the connection of a session the change revoked, but not
the connection a connection-per-space client closes on its first refusal of a
space. A host with other word, such as a notice naming the space, or a person
asking it to try again, calls `retrySpaceAccess(space)` itself. The retry opens
the session once more through the memory server's ordinary admission, so it
admits only what that admission would. An admission reaches the computations
above through the same access-change observer, and repeats every load the
refusal failed, so a computation that read a document of the space without
calling `spaceAccess(target)` runs again too. A refusal leaves the answer
`"none"`. It acts only on a space the runtime has opened, and asks for admission
only while that space's session is refused, or while its first connection never
completed a handshake (described below), one attempt per call. A session that
stands is left alone, except that loads a failed repeat left recorded are
repeated. The session also opens again when something reads a document of that
space that the replica has not asked for.


Across the worker boundary, a retry of a space asked for while another retry of
that space is still in flight shares it rather than asking again, whoever asks:
a host calling `RuntimeClient.retrySpaceAccess(space)`, or one of the two
callers built in. The renderer's "Access unavailable" placeholder carries a
Retry button, which asks for the space whose refusal it stands in for. A refusal
removes the handlers of the content it stands in for, and leaves this one. The
shell asks on the person's behalf when they may have been granted access since:
on navigating into a space the runtime reported refused (`spaceaccesslost`), and
on the page's `focus` or `visibilitychange` to visible, for every space the
runtime has reported refused, since a view can show content of a space other
than its own. Both are event-driven, with no timer behind them. While a retry of
the space is in flight, whoever asked for it, the placeholder is `aria-busy` and
reads "Retrying…" after the button. The button itself stays as it was, so it
keeps keyboard focus, and pressing it again shares the retry in flight. An
admission re-renders the refused content; a refusal leaves the placeholder as it
was before the retry. The placeholder's `data-space-access-retries` attribute
counts the space's settled retries, which is what a test waits on to know that
a retry has been decided.

Asking the worker to read a space that refused the runtime, whether opening
its root or a piece in it, resolving a slug in it, or listing a record's fields
with `CellHandle.fields()`, fails, rather than answering as though the space
held nothing: a piece or a slug the runtime read before the refusal is still
in its replica, and a slug resolution reaching nothing says nothing about the
name. A redirect from another space landing in it fails the same way. Such a
request fails with
`RuntimeErrorCode.SpaceAccessRefused`, so a host that missed the space's one
`spaceaccesslost` still tells the refusal from other failures, and can show the
space as out of reach rather than wait on it. The shell does not read the code:
a page load failing with it shows the shell's ordinary load error, where one
failing with `SpaceDeleted`, `SpaceNotFound`, or `SpaceUnreachable` gets a
message of its own. A deleted space's refusal fails
with `RuntimeErrorCode.SpaceDeleted` instead, as
[A deleted space](#a-deleted-space) says. The code is what the storage manager
reports for the space, through `spaceAccessError(space)` or
`authorizationError(space)`, and `isSpaceAccessRefusal()` recognizes those
errors. The memory server sends the refusal of one operation in a space the
runtime may still read, such as a write the principal has no grant for, as an
`AuthorizationError` too, and a request failing on one of those carries no
code.

An admission also crosses the worker boundary as `spaceaccessrestored`, naming
the space, whoever asked for the retry that decided it. The shell drops the
loads of that space it remembered as failed, a piece's or the space root's, and
runs again each one a view is showing, so a refused space's home or piece
appears once access is granted, without a reload.

A space whose first connection never completed a handshake, as when its memory
host was down or out of the network's reach, is retried the same way, and only
when asked: the runtime fails its loads at once rather than dialing again for
each. Such a space is never refused, so it gets no "Access unavailable"
placeholder; a load of it fails with `RuntimeErrorCode.SpaceUnreachable`. The
shell asks the runtime to retry every such space
(`RuntimeClient.retryUnreachableSpaces()`) on the occasions it retries refused
ones, on the browser's `online` event, and when the person presses "Try again"
on the failed load, which shows while a retry is in flight. A retry that reaches
the space crosses the worker boundary as `spaceaccessrestored` too, so the
failed load runs again as it does after an admission.

## A deleted space

A deleted space
([random space identities](../specs/random-space-identities.md#deleting-a-space))
has a deletion tombstone where its access list was. The memory server refuses it
to every principal for good, with a refusal marked `deleted`, in every mode,
`off` included
([INV-15](../specs/memory-v2/09-invariants.md#inv-15--space-deletion)). To the
access calls that is a refusal like any other permanent one, on a serving
runtime as on a client, and for any principal:
`spaceAccess(target)` and `spaceAccessOf(target, principal)` return `"none"`,
`spaceMembers(target)` returns `undefined`, and `retrySpaceAccess(space)` is refused again, in `off` mode as in
the others. A deletion tombstone is not a list, so `spaceReaderRole()` finds no
role in it for anyone.

`spaceDeleted(target)` is what tells a deleted space apart from one the
principal has merely lost. Its `target` is a cell, as `spaceAccess(target)`
takes, or a well-formed DID string naming the space itself
(`isWellFormedDID()`), since deletion is a fact about a space rather than about
any value in it, and a list of spaces holds their DIDs. Any other string throws.

| Answer | When |
| --- | --- |
| `true` | the memory server has refused this runtime the space with the `deleted` marker |
| `false` | the server has admitted the runtime to the space, or has refused it without the marker |
| `undefined` | in a computation, the server has not yet answered for the space; anywhere, the runtime has no memory server it can ask about the space, or `target` was passed as `undefined` |

A call about a space the runtime has not opened opens it, by reading the space's
access-list document through the call's transaction as `spaceAccess(target)`
does, so the memory server answers for it. The run waits for that answer, not
with a retry or a poll of its own but through a notice of an open's answer,
which the storage manager gives when the memory server admits or refuses a
session's open (`subscribeSpaceAnswer()`), and which the runtime's
`SpaceAccessWatch` and `awaitSpaceAnswer()` wait on. Its `spaceOpenObserver`
says only that an open has started.

- A reactive computation gets `undefined` at once, and is run again when the
  answer arrives. The runtime waits for the notice of the open's answer, and
  runs the computation again through `Scheduler.invalidateAction()`: an
  admission to a space with no access list, as in `off` mode, delivers no
  document the computation read, so no document is what wakes it. A refusal
  that comes later, as when the space is deleted while its session is open,
  reaches it through the storage manager's access-change observer
  (`subscribeSpaceAccessChange()`), as it does for `spaceAccess(target)`. A
  first answer that is a refusal reaches the computation both ways, and the
  second run that may cost changes nothing. An open that ends with no answer
  runs nothing again, and leaves the computation `undefined` until the space's
  session opens again, as when a lost connection comes back: that open is
  answered, and its answer noticed, like the first.
- A handler does not see `undefined` for a space it is waiting on. The call
  records the space as pending, as a run records an `inSpace()` name it cannot
  resolve yet, and the run's transaction is dropped. Once the run has ended,
  the runtime waits for the server's answer for each pending space, and only
  then ends the run with `RetryImmediately`, so the handler runs again with the
  answer in place. `RetryImmediately` re-queues at once, so the wait has to
  come first: raised before the answer arrives, it would run the handler again
  against a space still unanswered. If the space's load fails instead, with no
  answer coming, the event fails as an event whose required load failed does
  (`finalize()` in `runtime/runner/src/scheduler/events.ts`), and is not run
  again. An unserved event sent with `retries: false` is not run again either,
  as for an `inSpace()` name: it is dropped once the answer arrives. A served
  run is run again whatever its event's `retries`, as it is for an `inSpace()`
  name, since the serving runtime owns its result. A serving runtime reads a
  foreign space through a cross-space session, which the serving plane's
  foreign grant decides rather than the principal's own access, and the grant's
  refusal of a deleted space carries the `deleted` marker (INV-15); that
  session's open is answered, and its answer noticed, like a client's. A space
  whose reads the serving runtime's own store supplies has no answer to wait
  for, as below.

The memory server sends no document from a deleted space, so a load of one ends
with no data. The storage manager settles that load as an absence rather than as
a failed load, whether the runtime learned of the deletion from a refused open or
from the revocation of a session it held on the space when the deletion
committed. So an event whose handler reads a document it has to load from a
deleted space runs, rather than failing or waiting on the load, and reads the
document as absent, and `spaceDeleted()` on the document tells the handler why
([events.md §5](../specs/server-side-execution/v2/events.md#5-failure-semantics)).

A runtime with no memory server it can ask about the space returns `undefined`
from both, and a handler is not run again: there is no answer to wait for. Such
a runtime is one whose storage manager has no sessions to report on, or one
that reads the space from a local store rather than from a memory server.

It can be called where `spaceAccess(target)` can: in a handler or a reactive
computation, and a call in a pattern body throws. Deletion is the same for every
principal, and the server refuses a deleted space to a serving runtime as it
refuses it to a client, so the answer does not depend on who asks, and a call in
a computation leaves its read scope as it is. Once `true` it stays `true`. A
space deleted after the server refused the runtime for another reason reads
`false` until a `retrySpaceAccess(space)` brings back the server's new answer.
That answer changes the space's verdict as a refusal or a readmission does: the
computations that asked are run again, and a `spaceaccesslost` marked `deleted`
goes out for the space, though one without the marker went out for its first
refusal. It tells a principal who names a space nothing the server's refusal of
that space does not already tell them.

`spaceaccesslost`, the runtime's notice of a refused space across the worker
boundary, carries `deleted: true` for a deleted space. For a space it reported
refused without the marker, it is sent again, with it, once the runtime learns
the space is deleted. Only that change sends it again: a deleted space refused
again sends nothing more. The renderer's placeholder for content of a deleted
space reads "Deleted" and has no Retry button, since no retry can admit anyone,
and the shell asks again neither when the person navigates into a deleted space
nor when the page regains focus. Asking the worker to open a deleted space,
whether its root, a piece in it, or a slug it held, fails with
`RuntimeErrorCode.SpaceDeleted`, and starts nothing and fetches no pattern. The
shell says on that failure that the space was deleted, in place of its load
error and with nothing to try.

A consumer that keeps a list of spaces, Home's shared-space catalog among
them, uses `spaceDeleted(target)` to put away an entry whose space is gone
([`shared-space-catalog.md`](shared-space-catalog.md#deleted-spaces)).

The memory server admits a space's deletion by its sole member, which
`cf space delete` sends, and from then on refuses the space marked `deleted`.

## Changing the level

`spaceAccess(target)` only reads. A handler changes a principal's entry with
`grantSpaceAccess()` and `revokeSpaceAccess()`, which
[`space-access-changes.md`](space-access-changes.md) describes.

## What it discloses

The answer names no principal. It tells a member only what a member can
already read, since the memory server serves the whole access list to anyone
holding `READ`, and it tells a non-member only that they are one.
`spaceMembers(target)` names every principal the list names, and does so only
to a principal the list grants access, for the same reason.

## The space's own DID

`spaceOf(target)` returns the DID of the space `target`'s value lives in, the
space `spaceAccess(target)` asks about. It is what a pattern writes into data
that has to name a space, such as an invitation to a room it has just created
with `PatternFactory.inSpace()`, which its recipient checks with
`isWellFormedDID()` before acting on it. It shares the internal resolution of
`target` with `spaceAccess(target)`, in
`runtime/runner/src/builder/space-access.ts`, so the two always name the same
space.

It can be called where `spaceAccess(target)` can: in a handler or a reactive
computation, and a call in a pattern body throws. The answer does not depend on
who asks, so a call in a computation leaves its read scope as it is.

| Answer | When |
| --- | --- |
| a DID | the space `target`'s value lives in, after following any links it holds |
| `undefined` | `target` was passed as `undefined`, or the run has named an `inSpace()` target whose space is not resolved yet |
| `undefined` | the links `target` holds run in a cycle, so they name no value in any space; `spaceAccess(target)` throws for such a `target` |

The second `undefined` comes from how `inSpace()` creates a space. A run that
names a space not yet resolved records the name, and when the run ends the
runner creates the space, discards everything the run wrote, and runs it again;
in that run the name resolves at once. Until then the child the call created
has no space, and neither has a cell linking to it, so `spaceOf(target)`
returns `undefined` for every `target` in such a run rather than a DID for the
cells it could resolve. Nothing the run wrote commits, so no DID it returned
could reach a document either way. The run after it returns the new space's
DID, for the child and for anything linking to it, and a later handler reading
the child from the data that run wrote gets the same DID.

With server execution on, a client creates no space for a name, since only the
serving runtime does. A client's run of a handler naming a space that has no
allocation record yet is a speculative echo of the serving runtime's run, and
withdraws instead of running again; a client's reactive computation is run
again a bounded number of times. So on a client, `spaceOf(target)` returns the
new space's DID only once the record has arrived. See
[client speculation](../specs/server-side-execution/v2/speculation.md).

The DID carries no label. A space's DID is an address rather than a principal,
and a stored reference to a cell in another space already records that space's
DID, so it is in data anyone holding the reference can read.

`spaceOfLink(target)` returns the DID that `target`'s own link records, without
following it, so nothing in that space is read: where `spaceOf(target)`
resolves the links `target` leads through, reading the document each one
names, this reads the link alone. A pattern holding many cells by link, as a
list of entries holding handles to rooms (`Cell<unknown>`) does, names each
one's space this way at no cost in the spaces they name. The two agree for a
link that names the document holding the value, which is how a handler that
resolved a cell before storing it holds it; for a link to a document that
links on, `spaceOfLink(target)` names the space of that first document. It can
be called where `spaceOf(target)` can, and returns `undefined` in the same two
cases its first two rows give.

## In a pattern test

`cf test` gives the test's space an access list, so `spaceAccess(target)`
returns a level there rather than `undefined`. A multi-user test's list holds a
level per user. A single-user test's space holds no list on the store `cf test`
creates, and gets one naming the test's identity as its only OWNER; a store a
caller supplies to the runner (`TestRunnerOptions.storageHost`) keeps any list
it already holds, and that list decides the level. The test lane's storage does
not enforce the list.

A `{ deleteSpace: cell }` step deletes the space `cell`'s value lives in, so
that `spaceDeleted(target)` returns `true` for it in the steps after
([the step format](../specs/PATTERN_TESTING_SPEC.md#test-step-format-discriminated-union)).
[The test's space and its access list](../common/workflows/pattern-testing.md#the-tests-space-and-its-access-list)
says how a participant declares its level.
