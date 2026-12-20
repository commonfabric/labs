---
status: historical
created: 2026-10-01
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# The principal a label attests

A pattern often holds a cell standing for a person — a profile, or a record
someone wrote — and needs that person's DID: to start a direct conversation
from a profile, or to check who created a room before accepting it.
`principalOf(target, kind)`, exported to patterns through the `commonfabric`
module, returns the one principal the label on `target`'s value attests. This
document says which claims it reads, what it returns when they do not settle on
one principal, what it reads to find out, and what the result discloses. The
implementation is `runtime/runner/src/builder/principal-of.ts`.

## The claims it reads

A principal claim is an integrity atom of the form
`{ kind, subject }`, where `subject` is a DID:

| `kind` | What the claim says | Written by |
| --- | --- | --- |
| `represents-principal` | the value stands for the subject, as a profile does | `RepresentsCurrentUser`, or `ownerPrincipal` |
| `authored-by` | the subject wrote the value | `AuthoredByCurrentUser` |

A pattern writes the runtime's placeholder as a claim's subject, and the
runtime replaces it with the principal the write acts for when it prepares the
commit. A pattern-written subject that looks like a DID is refused there, in
any spelling a reader could take for a claim, with one exception: a claim may
name, as a literal, the `ownerPrincipal` its schema declares, and a literal
`ownerPrincipal` is itself refused unless it is the principal the write acts
for. Either way, a claim the runtime admits names the principal the write acts
for.
`runtime/runner/src/cfc/represents-principal.ts` is the one definition of a
claim for both sides: the check `prepare.ts` makes on a write, and the readers.

`principalOf()` reads a claim as `exactPrincipalAttestations()` in that module
does. Which label entries it reads, and how strictly it reads a claim, depend
on the kind.

An `authored-by` claim is read from the value's root and its top-level fields,
in exactly the form a runtime mints: an object of `kind` and `subject` and
nothing else, with a subject that is a well-formed DID as written. It is not
read from deeper down, which describes a document the value links to, nor from
an entry a link carries from the document it points to (one observed as
`followRef`).

A `represents-principal` claim depends on whether the value holds a name its
owner wrote: whether its `name` field, followed through its links, holds a
string with something besides whitespace in it.

- **With a written name**, only the entries on `name`, of any observation class,
  and the root's own count. A written name is its owner's own claim about whose
  the value is. A field still at its default can carry the principal of
  whichever runtime set that default up, beside the owner's or in its place, so
  a profile whose untouched fields carry another runtime's principal still
  names its owner.
- **With no written name**, every entry the value's label holds counts: every
  path at or beneath the root, and every observation class, the entries a link
  carried included. A value whose entries name two principals names neither,
  and a value whose own fields name no one represents whoever a deeper or a
  link-carried entry names.

A `represents-principal` claim counts when it is an object whose `kind` is
`represents-principal` and whose `subject` is a string beginning `did:`,
whatever other keys it holds (`profileClaimSubject()`). An atom in any other
form, the `<kind>:<subject>` string form among them, is skipped rather than
refusing the read. This is the reading an earlier reader of profiles in this
system already applied, so the two read a profile alike. The custody seal's
seats are the exception: the seal reads them in exactly the form a runtime
mints (`mintedProfilePrincipals()`), since it writes the principal where every
reader of the room sees it. `isWrittenProfileName()` and
`representsPrincipalEntries()` in
`represents-principal.ts` decide this for every reader of a profile's
principal: `principalOf()` and `principalsOf()`, the host's
`attestedPrincipalsAt()` (the pieces controller's root check and the
profile-space root repair), the custody seal's seats, the profile badge, the
authorship check, and the worker's text-integrity boundary.

`target` is followed through any links it holds first, so a cell holding a
link to a profile returns the profile's principal.

## The label on a field that holds a link

A field that links another document has a label of its own, on the document
holding the link: what the runtime stamped there when the link was written,
such as `represents-principal` for whoever wrote a field typed
`RepresentsCurrentUser`. That is a different fact from what the linked
document's label says. A panel's `addedByProfile` in the Loom root links the
profile its adder acted under: the profile's label names its owner, and the
field's names who acted. The root admits only a profile whose owner is the one
acting, but the two labels remain separate facts, and a reader that needs who
acted reads the field's.

`principalOf(target, kind, { label: "written" })` and the same call of
`principalsOf()` read the field's label, where the default, `"resolved"`,
reads the label on the document the field's value resolves to. Links on the
way to `target` are followed, and so is a redirect stored there, which is where
a write to `target` would land; a link `target` holds as its value is not. The
claims are read in the same places relative to that field as in the default
read. For an `authored-by` claim, the copies of the linked document's claims
that the link carries are not counted. For a `represents-principal` claim they
count when the linked value holds no written name, as every entry does then.
For a field holding no link, the two reads are the same.
`options` throws when it is not an object, or when its `label` is neither
`"written"`, `"resolved"` nor absent; an absent `label` means `"resolved"`, and
other keys are not read.

## What it returns

| Result | When |
| --- | --- |
| a DID | the claims of `kind` it reads name exactly one principal |
| `undefined` | they name none, or more than one |
| `undefined` | for `authored-by`, a claim there is in any other form: extra keys, a padded subject, a subject that is not a DID, or a claim of either kind in the string form `<kind>:<subject>` |
| `undefined` | `target` was passed as `undefined` |
| `undefined` | the label cannot be observed: the document is missing, or its read is refused, by construction or by the storage manager |
| throws | the stored label is in a form this build cannot interpret, or the transaction's read of it fails |

`undefined` means that the label names no verified single principal of that
kind, and a caller refuses whatever needs one. It never guesses. A label that
names two principals, or holds a claim some writer other than a runtime could
have spelled, gives no answer rather than the first or the likeliest one. A
`target` of `undefined` is one not known yet: a computation taking its target
by value reads `undefined` while the value cannot be read.

A label the caller cannot observe gives `undefined` too, as missing metadata
does. That covers a read refused by construction, as a serving runtime refuses
another space's scoped instances, a read the storage manager refuses, as it
does a space whose access list denies the reader, and any other target whose
label the caller cannot see. CFC spec §4.6.4.1, Label Metadata Observation
Profile, has label introspection normalize these hidden cases rather than tell
them apart from missing metadata, and `principalOf()` follows it, so an
unobservable label and an absent one read alike. A label that is stored but in a form this build
cannot interpret is not one of them: that read throws, as does a failure of
the transaction's read itself. A `kind` other than the two above, or a
`target` that is neither a cell nor `undefined`, throws too.

## Every principal a label attests

`principalsOf(target, kind)`, exported beside `principalOf()`, reads the same
claims in the same places and returns all of them: `[]` when the label attests
none of `kind`, and the DIDs it attests, in the order they first appear, when it
attests one or more. A label the caller cannot observe gives `[]` as well,
normalized with missing metadata as it is for `principalOf()`, since neither
leaves a claim to read. It returns `undefined` where `principalOf()` does for a
claim in any other form and for a `target` of `undefined`, and it throws where
`principalOf()` throws. It can be called where `principalOf()` can, and reads
what `principalOf()` reads.

`principalOf()` returns `undefined` both for a label attesting no principal and
for one attesting several, which suits a caller that refuses whatever needs a
verified principal. A caller that must admit a value nobody attests and refuse
one somebody else does reads `principalsOf()` instead, so that a contested
label is refused rather than admitted as an unattested one. The Loom root's
`addPanel` reads its occurrence's `addedBy` field that way.

## Whose own profile a profile is

`profileOwnerOf(profile)`, exported beside them, answers the one question
every reader of a person's profiles asks: whose own profile `profile` is. It
returns the principal `principalsOf(profile, "represents-principal")` returns
when that is exactly one, and only when the profile's `name`, followed through
every link it holds, stays within the profile's own documents: the profile's,
and those whose `result` back-link, which setup writes and no pattern can,
names it. Otherwise, and for a `target` of `undefined`, it returns `undefined`.
It is the rule `profileOwnerAt()` in `runtime/runner/src/profile-owner.ts`
states, which hosts apply through `profileOwnership()`. It can be called where
`principalOf()` can. It loads the profile and each document its name links
through when the local replica has not seen them, including a profile reached
through `linksOf()`, which loads no list targets. A computation runs again as
those documents arrive; in a handler, a profile or name document still loading
withdraws the handler, which runs again once it arrives.

## Whom a value's own cell represents

`writtenPrincipalOf(target)` returns the principal `target`'s value's own cell
represents: the one principal that the label of the cell a write to `target`
lands in names at its root as the one the value represents, read in the form the
runtime writes, and only when no claim anywhere in that label names anyone else.
The value must be the whole of that cell, the cell must be in the space of the
document holding `target`'s field, and it must not hold a link to a value
elsewhere: a value at a path within a document reads with that document's label,
which says whom the document represents, and a link stored in the cell leads to
a value it does not hold. Otherwise, and for a `target` of `undefined`, it
returns `undefined`. The label says nothing of who pointed `target` at that
cell, since the links on the way, write redirects among them, are followed. A
cell in another space is refused, since its label says who wrote the value
there, not that anyone put it at this field. A reader therefore names the field
through the document holding it, as `profile.key("picture")` does: a write
redirect of the reader's own to the field, stored in another space, is refused
like any other. A profile's space lets anyone write, so within it a client that
ignores write policies, or any writer while the field stores no policy, can
still point a face field at another cell the owner wrote there. A write declared
`RepresentsCurrentUser`, as a profile's `setPicture` is, labels the value with
the principal it acts for, so `profileFace()` in
`patterns/system/profile-face/profile-face.ts` compares it with
`profileOwnerOf()` to decide a profile's face. It is the rule
`writtenPrincipalAt()` in `runtime/runner/src/written-principal.ts` applies for
a host, and it can be called where `principalOf()` can.

`resultOwnerOf(target, field)` reads no label: it names, as `space/id`, the
pattern whose result the document `target` is in back-links, when that
result's own `field` is that document, or returns `undefined` otherwise, for
a document no pattern's setup derived, and for a `target` of `undefined`.
Without `field` it checks only whose the document is. A handler that decides
by several cells it is bound to checks each by the field it must be, so that
a binding of another pattern's cells, or of the right pattern's cells in each
other's places, is refused, as Home's `setProfileRetired` and
`registerSharedSpace` do. Its reads, like `profileOwnerOf()`'s, are ones a
computation reruns on. A cell whose root holds
a link stands for the linked document, so such a cell names that document's
owner; Home hands its handlers the space of the earlier default it holds that
way (`legacyDefaultProfileSpace`), a cell of its own, instead.

## Where it can be called

| Where the call runs | Result |
| --- | --- |
| A handler | the principal, read through the handler's transaction |
| A reactive computation (`computed()`, `lift()`) | the principal, read through the computation's transaction |
| A pattern body | none: the call throws |

A handler is the usual place: a handler that receives a cell in its event, such
as the room an `accept` names, can ask about that cell directly. The answer
does not depend on who is asking, so a call in a computation leaves the
computation's read scope as it was.

## What it reads

The call reads the target's stored label, and, for a `represents-principal`
claim, the value's `name`, followed through its links to see whether it holds
a written name. It reads no other contents of the value beyond the link
pointers needed to resolve the target and its `name`. Following those links
probes whether each is a link, and outside the label those probes and the name
are the only reads of the value's document it makes. The label is read through
`readStoredCfcMetadata()`, the runtime-internal verifier read the rest of the
runtime uses for label metadata, and the name through the same kind of verifier
read, both in the calling code's own transaction. So reading the name adds no
confidentiality to the transaction. Each read is a dependency like any other,
so a computation that called `principalOf()` runs again when the label or the
name changes. An `authored-by` claim reads no field of the value beyond the
pointers that resolve the target.

A document whose load is still in flight has no label to read yet, and that is
not its state. A computation needs nothing for it, since the load's arrival
runs the computation again. A handler runs once per event, so in a handler the
call withdraws the run instead, through the transaction's
`dispatchedHandlerNotRun`, and the scheduler runs the handler again once the
load lands; this is what lets a served handler read the label of a cell its
event names, a cell whose document the serving runtime may never have read
before. The call withdraws only when the replica has no local basis for the
document, not even a confirmed absence, and a load for it is in flight. A
withdrawal therefore always has a load to wait on: once the load for a
document that does not exist has settled, its absence is confirmed, and the
handler's next run reads it as unlabeled and gives `undefined`. A handler
reading a `represents-principal` claim withdraws the same way while the
document its target's `name` resolves to is loading. A computation reads a
name still loading as not written, and runs again when it lands.

## What the result discloses

What a claim names is public by design. The label-metadata classification in
[the label-metadata confidentiality design](../specs/cfc-label-metadata-confidentiality.md)
§2 classes the `kind` and the `subject` of both claim kinds as public: they are
the attribution a product displays, and the replica already carries them to
every client holding the value. So the observation of a claim adds no
confidentiality to the result, and the call records no label-metadata
observation on the transaction; the transaction's recorder keeps only labeled
ones. The rest of what the calling code read labels what it writes, as it
would without the call.

The classification is consulted on every call rather than assumed. If it ever
classed a claim's subject as anything but public, `principalOf()` would throw
rather than return an unlabeled copy of it, since nothing carries a label for
an integrity atom's field.

`principalOf()`, `principalsOf()` and `inspectConfLabel()` are the
pattern-facing surfaces for label metadata. All read inside the observing
transaction and take the cell whose label they read as their target;
`principalOf()` and `principalsOf()` also accept a target of `undefined`, for
which they return `undefined`.

## What the DID can and cannot do

The DID returned is data. A pattern can compare it with `currentPrincipal()`,
check it with `isWellFormedDID()`, store it, or pass it to
`grantSpaceAccess()`. It cannot turn it back into a claim for anyone else:
written into a label as a claim's subject, it is a literal DID like any other,
and the write is refused, unless the schema declares that DID as its
`ownerPrincipal` and it is the principal the write acts for. The claim then
names the same principal the placeholder would have.

## How far the answer can be trusted

A claim is as trustworthy as the runtime that minted it. On an honest runtime a
claim names the principal the write acted for, and nothing a pattern writes can
change that. The memory server does not check a claim against the session that
committed it, so a modified client can store a claim naming anyone, just as it
can write any record its access allows. A claim binds honest runtimes, and does
not hold against a modified client.

An `authored-by` claim says whose authority the write ran under, not that the
person asked for it; [`current-principal.md`](current-principal.md) covers
authority and intent.

## Tests

`runtime/runner/test/builder/principal-of.test.ts` covers the reader against
stored labels of each shape above, a profile with and without a written name
whose other fields carry another runtime's principal, claims the runtime minted
in a handler
(`authored-by` against that handler's `currentPrincipal()`, and
`represents-principal`), the refused pattern-written claim and the refused
write-back of a returned DID, the reads the call makes, a lift that runs again
on a label-only change beside one that holds the same cell and does not, a
lift that runs again once the name is written, the
withdrawal of a handler that reads a document still loading beside the cases
that do not withdraw, and the call in a compiled pattern's handler and
`computed()`. `runtime/runner/test/executor-cross-space.test.ts` covers a
served handler reading the label of a foreign document its event reaches
through a link chain, and one whose chain reaches a document that does not
exist.
`runtime/runner/test/cfc/represents-principal.test.ts` covers
`exactPrincipalAttestations()` for both kinds, and the written-name rule as
`authorPrincipalCandidates()` and `exactPrincipalAttestations()` read it.
