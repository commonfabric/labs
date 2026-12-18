<!-- @reviewed 2025-12-10 docs-rationalization -->

# Home Space and User Identity

## Overview

The **home space** is a special space where the space DID equals the user's
identity DID. Every user has exactly one home space that is automatically
available when they authenticate.

```
Home Space DID = User Identity DID = runtime.storageManager.as.did()
```

## Identities, Home Spaces, and People

Because the home space DID and the identity DID are the same value, home spaces
and identities are one-to-one by construction. Every identity has one home
space, and every home space belongs to one identity.

An identity is a keypair, not a person. There are no accounts, so the system has
no way to know that two identities belong to the same human, or that one
identity is driven by several humans or by automation. Treating an identity as a
person is an assumption a caller layers on top, not a property the system
provides.

Work that counts people — daily active users, for example — rests on that
assumption. What the assumption costs, and what the server records about the
identity behind a session, are covered in
[`docs/features/active-user-counting.md`](../../features/active-user-counting.md).

## Purpose

The home space provides a persistent, user-owned storage location for:

- **Favorites** - A singleton list of favorited pieces that works across all
  spaces
- **Profile** - A list of the user's shared profiles, plus the chosen default
- **Spaces** - A managed list of spaces the user has created or bookmarked
- **Agent queue** - The index of the user's agent runs, and their registered
  runner
- **Settings** - User-level preferences including `defaultAppUrl`

## Favorites

Favorites are stored on the home default pattern at
`homeSpaceCell.defaultPattern.favorites`. This design means:

1. **Singleton per user** - There is ONE favorites list per user, regardless of
   how many spaces they access
2. **Cross-space** - Favorites persist and are accessible from any space the
   user visits
3. **Identity-tied** - Favorites are tied to the user's identity, not any
   particular space

### Accessing Favorites

Favorites are reached through the runtime's favorites manager
(`FavoritesManager`, exported by `@commonfabric/runtime-client`), which reads
and writes the home space's default pattern directly. A piece is addressed by
the space it lives in, its entity id there, and the scope that id resolves in,
carried as the one `FavoritePieceAddress` value since one id in two scopes is
two documents:

```typescript
// Shown for illustration only.
const favorites = rt.favorites();
const piece = { space, pieceId, scope: "space" };

await favorites.addFavorite(piece);
await favorites.removeFavorite(piece);

const entries = await favorites.getFavorites();
const unsubscribe = favorites.subscribeFavorites((list) => render(list));
```

An entry is keyed by that whole address, so favoriting the same piece twice
replaces its entry rather than adding a second one, removing it reaches that
entry whatever else the list holds, and one id favorited in two scopes holds
two entries rather than one. A space-scoped address names no scope in its key,
that being the scope an address defaults to; only a narrower scope is written,
and that elision is what keys every favorite in durable storage.

## Profile

A user can have **multiple** shared profiles (e.g. Work / Personal / Family).
The home default pattern stores them as a list, plus a chosen default and a
most-recently-used (MRU) ordering:

- `homeSpaceCell.defaultPattern.profiles` — the list of profile links (each a
  cross-space link to a `profile-home.tsx` piece in its own space).
- `homeSpaceCell.defaultPattern.defaultProfile` — a slot holding, under
  `profile`, the link to the profile `#profile` resolves to in headless mode and
  that the picker selects by default; no `profile` while none is chosen. The
  link sits under a key because a handle to a cell whose root holds a link
  denotes the cell that link names, so a link stored at the root could be set
  once and never re-pointed.
- `homeSpaceCell.defaultPattern.legacyDefaultProfile` — a default chosen before
  the slot, kept as a link at the root of its cell. It is the default while the
  slot holds none, and nothing writes it. A home that has not yet run with the
  slot keeps its default this way in `defaultProfile` itself; `#profile` reads
  it from there, and the picker it shows for such a home offers no "Set
  default".
- `homeSpaceCell.defaultPattern.mru` — recency-ordered links; drives ordering
  after the default.
- `homeSpaceCell.defaultPattern.retiredProfiles` — links to the profiles the
  user retired. A retired profile keeps its link in `profiles` and is not one of
  the user's profiles: `#profile` never answers with it and leaves it out of its
  candidates, and a retired default is no default. Its space and data stay on
  the host, so a link to it held elsewhere still shows it. The picker's Remove
  control retires a profile after asking to confirm, through the handler
  Home's `retireProfile` stream binds (`setProfileRetired`), and
  `cf profile retire` sends that stream from the command line. The picker
  lists the retired profiles that are the user's own listed ones apart, each
  with a Restore through the same handler, as `cf profile restore` sends
  Home's `restoreProfile`; a restored profile is one of the user's profiles
  again. Restoring removes whatever links the list holds into the space the
  event names. Retiring refuses a profile that is not one of the user's live
  profiles, those `profiles` lists that are the user's own (see below) and
  not retired, and it refuses the profile `#profile` returns for a runtime
  that names no preferred profile: the default when one is set, and otherwise
  the first live profile by MRU and then by list order. Retiring that profile would move `#profile` to another
  profile without the person choosing it, so another default is set first. The
  last live profile is always that profile, so it cannot be retired. The picker
  offers no Remove on that profile's row. Retiring a profile does not change
  any access. The retired profile stays on the roster of every room or space it
  joined. Its principal, which the person's other profiles share, keeps the
  access those rosters give it. An offer addressed to it (`toProfile`) still
  lands in the inbox it points at, which is normally the private inbox all of
  the person's profiles share. A space whose recorded profile is retired
  keeps that record, and `sharedSpaces.profiles` reads it as `retired`
  ([Social-space collection](#social-space-collection)).
- A profile whose space is
  [deleted](../../specs/random-space-identities.md#deleting-a-space) is
  retired. The memory server refuses its space, with the `deleted` marker,
  which is not the absence of a missing profile's document, and its `name`
  cannot be followed, so it is never one of the user's own profiles. Until it
  is retired, `#profile` cannot read it, and if it leaves no other live
  profile, `#profile` reports an error rather than opening profile creation
  ([`wish.md`](wish.md)). Retiring it records the deletion: a retired profile
  is skipped before it is read, so once it is retired and no live profile is
  left, the roster is empty and `#profile` opens profile creation. The
  runtime that holds the person's Home sends `retireProfile` for a profile
  `profiles` lists when it is refused that profile's space with the `deleted`
  marker, as it sends the catalog's `markDeleted`
  ([`shared-space-catalog.md`](../../features/shared-space-catalog.md#deleted-spaces)),
  through the same `PiecesController.markDeletedSpace`
  (`retireDeletedProfileOf()`). `setProfileRetired` admits such a
  profile in place of the ownership test it can no longer pass: its link is in
  `profiles` and `spaceDeleted(space)` returns `true` in the handler, asked by
  the handler itself, so an event naming a profile that is not deleted is held
  to the usual refusals. The refusals that keep `#profile` from moving without the
  person choosing do not apply, since a deleted profile is none of the live
  ones they protect. Where the memory server has not yet answered for the
  space, the handler runs again once it has, under the conditions
  [`shared-space-catalog.md`](../../features/shared-space-catalog.md#deleted-spaces)
  gives for `markDeleted`. The picker lists a deleted profile apart, by its
  space and marked deleted, with no control. It shows no name, since a
  profile's name is kept in its own space, which is gone. `restoreProfile`
  refuses a deleted profile.

Each profile lives in its own space, created with the anonymous
`PatternFactory.inSpace()` — one allocation per creation, each a new space with
a random DID that owns itself (`selfOwned`) and declares the `profile` kind: its
ACL grants its own DID OWNER and the wildcard `"*"` WRITE, and the creating
user, who is not in the list, holds instead a delegation the space's key issued
over it before being destroyed. The home space records that delegation beside
the allocation, in the list under the cause `{ delegations: <space DID> }`, in
the commit that appends the profile link; the record is a list so that a
delegation issued later, with another command or policy, has a place beside it.
A runtime loads every profile's delegations at startup
(`Runtime.loadProfileDelegations`) so its sessions on the profile space act
under the profile's own grant ([profile
delegation](../../specs/profile-delegation.md)). The creating runtime holds the
delegation from the moment the key signs it, so the commit that places the
profile and the copy of its pattern into the space are made under the profile's
grant too, and creation needs nothing from the wildcard. A profile created
before profiles owned themselves names its creator as owner and has no
delegation; it keeps opening on the creator's grant. The wildcard WRITE is there
because a runtime showing a profile writes into the profile's space, so a
visitor needs more than READ. CFC owner-protects the profile's data fields that
store an owner policy, and `setPicture` takes a picture from the owner alone, as
below; the edit form's drafts and view state are per session; nothing else in
the space is protected from a visitor (a *named* `inSpace(name)` would put every
profile created under one name in one space) — running
`/api/patterns/system/profile-home/profile-home.tsx`; the link is appended to
`profiles`. The home Profile tab renders the **profile picker**
(`profile-picker.tsx`): it lists profiles, lets the user create more inline,
pick the default, and stamp MRU. There is no `profileName` mirror field anymore.

Each profile field holds a write redirect to an internal cell of the profile
that holds the field's value, and the field's writer writes that cell. Two
labels describe the field. The profile document's label at the field is
minted when setup installs the field: it names the profile's creator on a
profile created with the field, and no one on a profile that gained the field
in a later release, since a source update is no principal's act. The value
cell's own label is minted by the write that stored the value. Only the second
says whose word the value is, so a reader that relies on who a field
represents reads the value cell's label and takes the field as the owner's only
when that label names the owner alone. A pattern reads it in a handler or a
reactive computation, since the call throws in a pattern body, with
`principalOf(profile.key(field), "represents-principal")`; a host reads it with
`cfcLabelViewForResolvedTarget()`. Like every claim, it binds honest runtimes
only: the memory server does not check a claim against the session that
committed it ([`principal-of.md`](../../features/principal-of.md)).

A profile's face is its picture, the blob its `pictureBlob` names or else the
bytes its `picture` holds, or else its legacy `avatar` text, the first of these
whose value's own cell represents its owner. The runtime decides whom a value's own
cell represents by one rule (`runtime/runner/src/cfc/written-principal.ts`): the
one principal the label of the cell a write to the field lands in names, when
the value is the whole of that cell, that cell is in the space of the document
holding the field, and no link stored there leads elsewhere. That label says
nothing of who pointed the field at the cell. A cell in another space is
refused, since its label says who wrote the value there, not that anyone put it
at this field. Within the profile's space, a client that ignores write
policies, or any writer while the field stores no policy, can still point a
face field at another cell the owner wrote there. A reader names the field
through the profile, as `profile.key("picture")` does: a write redirect of its
own to the field, stored in its own space, is refused like any other. A pattern
asks with `writtenPrincipalOf()`, a host holding a runtime with
`writtenPrincipalAt()`, and a host holding cell handles with
`observeWrittenPrincipal()` from `@commonfabric/runtime-client`, beside
`observeRepresentedPrincipal()` for the owner. Each of those two observers
passes every report a second argument, a `LabelReading`: `"current"` when the
report was read from the label the worker delivered with the value, `"refused"`
when the worker refuses the cell, and `"stale"` when the label the handle holds
is not that label. Only a `"current"` report can name a principal. Patterns read
a face with `profileFace()` from
`patterns/system/profile-face/profile-face.ts`, which compares that principal
with `profileOwnerOf()`; `cf-profile-badge` compares it with the principal its
seal shows. So a picture someone other than the owner set, which earlier
releases allowed, or one stored without a label, is not shown as the owner's
face.

A field's writes are checked only once a write stores its policy in the value
cell. A field with a default, such as `name` or `bio`, has its owner-protected
policy stored with the default when setup writes it. On a profile created with
the field, its creator is then its owner, and anyone else's write is refused.
On a profile that gains the field in a later release, setup stores the policy
on nobody's behalf, and the first principal to write the field becomes its
owner. Where the profile stores a record of its creator, which only the
experimental `pieceCreatorRecord` option writes and which awaits a ruling on
the CFC specification, that creator is its owner instead
([protected initialization](../../specs/cfc-protected-initialization.md)).

`setPicture` refuses every writer but the person whose own profile it is, by
the rule `profileOwnerOf()` applies, so no one can set the picture of a profile
that is no one's own through it. It writes `pictureBlob` for a picture
sent as a blob and `picture` for one sent as bytes, empties the other, and
each of the two fields stores and declares its policy as this paragraph says
of `picture`. A profile created under a release that gives
`picture` its default, empty bytes, or that gains the field in such a release,
stores the field's owner-protected policy as `name` does. A profile created
while the field had no default stores no policy there until the first write
through `setPicture` stores the one it declares, and until then any writer can
store bytes there directly, with no label. The policy `setPicture` declares
names it as the field's only writer and labels each picture with its writer,
but binds no owner. A picture an earlier release let anyone set carries the
label of whoever set it, and binding an owner from that label would give the
field to them. A new field has a default, or a writer that declares
`RepresentsCurrentUser`. A field with neither stores no policy, and nothing
checks or labels its writes.

The create passes `root: true`, so the profile is its space's root: the space's
genesis commit reserves the root's address, the space cell's `defaultPattern`
links the profile there, and a host holding only the profile space's DID
reaches the profile as it reaches any space's root.

A profile space whose genesis reserved no root, which is every profile space
created before the create passed `root: true`, gets its profile as its root when
its owner next brings Home up, if Home lists the profile and the space has no
root or one the repair below replaces. A runtime worker's bring-up of Home repairs each
profile that Home lists and that the worker's identity owns, or, for a profile
whose space owns itself, holds the delegation that space issued, which Home
records, once per worker, as part of the housekeeping it starts beside the
private inbox ensure
(`PiecesController.repairProfileRoots()`). Home opens without waiting for the
repair, and a failure is logged and tried again at the worker's next bring-up of
Home. `cf profile repair-root` makes the same repair, run by an operator across a
store or by the person over their own Home's profiles (the
[CLI README](../../../runtime/cli/README.md) describes running it). The repair
links the existing profile as the space cell's `defaultPattern` where the space
has no root, and where its root is one a space-root ensure created and nothing
was added to: a client's open of the space by its owner creates one, and so,
with server execution on, does the server when any session opens the space.
Any other root it leaves alone, and that space's profile stays a profile its
space does not have as its root. A repaired profile is not at the reserved
address, since a genesis commit cannot gain a reservation afterward, and it is
a root like any other in a space that grants every principal `WRITE`: anyone
can link something else there. `getSpaceRootPattern()` returns whatever root
the space cell links, or `undefined` when it links none, and throws the server's
refusal when the server refuses the reader the space; it does not ask whether
the root is a profile or whom it represents. So a host that finds a person's
profile from the space's DID makes those checks itself: it takes the root as the person's profile only when the
root is a piece in that space, rather than a path into one, and its label says
it represents the person the host expects. Until the repair reaches it, a
profile in such a space is reached only through a link to it, such as the one
in `profiles`.

`profiles`, `defaultProfile`, `mru` and `retiredProfiles` are profile-link data
with CFC write contracts, and each cell Home keeps them in declares its
contract itself, so the contract labels the document the cell is, whether Home
created it or an older Home already held it before its source updated. An
untrusted write to any of them, through Home's result or to the document
itself, is refused. `profiles` is written by the profile create, under the
create surface's UI contract, `mru` by `setMruProfile` and the `defaultProfile`
slot by `setDefaultProfile`, each under the picker's, and `retiredProfiles` by
`setProfileRetired`, on the elements and the container alike, asking for no
gesture; Home's `retireProfile` and `restoreProfile` streams are its two
bindings. A default chosen
before the slot, `legacyDefaultProfile`, is a link at the root of a cell
nothing writes now; its contract names `setDefaultProfile`, so nothing else can
replace it either, and Home says its space as `legacyDefaultProfileSpace`,
which is what its handlers and the picker read, since a handle to a cell whose
root holds a link denotes the linked profile. Any pattern that reaches Home's
streams can retire or restore a profile by sending those handlers' events. It
can send a profile's `setName` and `setPicture` events too, but the profile
takes a new name or picture only from its owner. What the contracts refuse is
a write by anything else. A link written into an older Home's lists before its source
updated stays there, and is subject to the rule below like any other.

A profile a list links is the person's own when its `name`, followed through
every link it holds, stays within the profile's own documents (the profile's,
and those whose `result` back-link names it), and its label names the person,
and no one else, as the principal it represents, read as every reader of a
profile's principal reads one: the claims on the profile's root and on its
`name`, among them the claim its name field's owner policy installs for its
owner when the profile is set up. That is one rule (`profileOwnerAt()` in
`runtime/runner/src/profile-owner.ts`), which hosts apply through
`profileOwnership()` and pattern code through `profileOwnerOf()`. Every reader
of which profiles are the person's requires it: `#profile`, a runtime's
preferred profile, the guard `retireProfile` keeps on the profile `#profile`
returns, `cf profile`, and Home's record of the profile acting in each social
space and its view of those records. A name borrowed from another document, a
name attested to anyone else, and a document carrying no label at all make no
one's profile, and a listed profile whose document is absent is left out too,
as is an entry whose links run in a cycle, which names no profile. The rule
makes one exception, for the shape a profile set up by an older
`profile-home.tsx` stores: its own `name` cell holds a link to the root of one
document in the profile's space that holds the name as a string, carries no
label and names no owner, and that document counts as the profile's own
(`isLegacyName()`).
A name stored before names were labeled carries no label on its value, but its
profile is its owner's through that installed claim;
`cf profile attest-name` labels the value too. Since the guard and the
registration decide by the lists their handler is bound to, each refuses a
binding missing one of them, and one where any list is not the field of its
name of the one result that owns the list the handler writes
(`resultOwnerOf(list, field)`), as each of Home's is, the registration's
catalog among them as Home's `sharedSpaceCatalogStorage`: a pattern that binds
Home's cells in each other's places, Home's retired list where its profiles
belong, say, is refused, and so is one that binds cells of its own.

The inline `#profile` wish UI uses the trusted profile-create
surface for the same creation event and does not navigate away from the current
view.

Patterns can discover profile data from any space:

```tsx
// Shown inside a pattern body.
const profile = wish({ query: "#profile" });
const profileName = wish<string>({ query: "#profileName" });
const portfolioItem = wish({ query: "#portfolio", scope: ["profile"] });
```

Shared pieces that directly render viewer-specific profile data should use a
user-scoped result schema for that rendered output, so each authenticated viewer
sees their own profile.

## Private Inbox

The home default pattern holds the user's private inbox in
`defaultPattern.privateInbox.piece`: a share inbox piece, in a space of its own,
where other people deliver offers to the user. The user has one inbox, whichever
side creates it. The host ensures the inbox the first time a runtime worker
brings up Home, and again at the worker's next bring-up of Home if that ensure
failed: it reads Home's holder and the profiles' pointers, and sends Home's
`ensurePrivateInbox` stream an event unless Home's handling of it would change
nothing, as [`private-inbox.md`](../../features/private-inbox.md) says. A worker brings up Home when a client asks it to
ensure Home is running, to create a space, or to run the Home space's root.
The shell asks for Home's root when it shows Home, and on every page, once per
runtime, asks for an existing Home to be running once the first piece the page
shows is on screen and the view has settled. That request brings Home up only
where Home's root records the pattern it runs, and otherwise creates and
starts nothing. Reading Home's root with `start: false`, opening another
space's root, and the `cf` CLI start no ensure.
The host decides by one profile: the first, in the order
`#profile` answers in (the default, then the MRU list, then `profiles` list
order), that points at an inbox. A loom daemon decides by the profile `#profile`
answers with too. Home keeps an inbox it holds while that profile points at it,
or while no profile points at an inbox. Otherwise the host vets the inbox that
profile points at, such as a loom daemon's, as a loom daemon vets one; Home
adopts it if it passes, and moves an inbox it held to
`defaultPattern.retainedPrivateInboxes`, a list kept so that what senders
delivered there stays readable. The host's share intake follows the offers in
the inbox Home holds and in each one it retains, vets each as the user, and
registers each one that passes in Home's shared-space catalog through Home's
`registerSharedSpace` stream; it leaves every offer in its inbox. Home creates
an inbox from `patterns/system/private-inbox/private-inbox.tsx` once, in a step
of its own that reads nothing labeled before it, and records it in
`defaultPattern.ownPrivateInbox`. The host has Home take that step, through
Home's `createOwnPrivateInbox` stream, before an ensure for which Home may need
it, and waits for it, so a creation that fails fails the ensure. Home takes that
inbox when it holds none and
no profile points at one, and in place of an inbox it did not make, such as a
loom daemon's, which it then retains. An inbox that fails vetting is neither
adopted nor replaced, and Home keeps what it holds, or holds none. While Home
holds an inbox, it points each profile that points at no inbox, or at an inbox
Home gave up or replaced, at it, through the profile's `inbox` field, which is
how a sender finds it, and leaves a profile pointing at any other inbox as it
is. While it holds none, as after a
failed vetting, a profile that points at no inbox stays unpointed. A failed
vetting is recorded in `defaultPattern.privateInboxRefusal`, under `refusal`:
the host's reason code, a link to the refused inbox, and when Home first
recorded it. Each ensure, which is to say the next bring-up of Home in a runtime
worker, that records no refusal itself clears it when Home adopts an inbox or
takes its own, when the deciding
profile points at the inbox Home holds, or when no profile points at the refused
inbox any longer. Nothing else clears it automatically in between, though the
owner can clear it by replacing the refused inbox, as below, and the owner's own
code can clear it, or record a refusal, by sending Home's `ensurePrivateInbox`
stream. It is read from Home's root like any other field of Home, the root being
the link the `#default` wish answers with, as "Custom Home Pattern" below says,
and Home shows it as a notice above its tabs, by its code and time alone. The
notice's "Use a new inbox" button, which a click on it sends, has Home clear the
refusal, keep its inbox or take its own, and point the profiles that point at
the refused inbox at it, and records that in
`defaultPattern.privateInboxReplacement`. The notice offers no button while Home
holds no inbox and the refused inbox is Home's own, which the click never takes.
A profile created once Home holds the inbox is pointed at it as it is created;
one created earlier is pointed by the next ensure. Home decides only when an
ensure runs, so a pointer that moves is
decided at the first bring-up of Home in the next runtime worker to start, once
the current worker's ensure has succeeded. A loom daemon does the same in the
other direction, adopting the inbox a profile advertises and never replacing a
pointer to a different one. A client that would otherwise create an inbox of its
own, as a loom daemon does, asks Home for it through
`defaultPattern.requestPrivateInbox`, naming the profile it finds the owner by:
Home ensures its inbox with an event naming nothing, which keeps Home's inbox or
takes its own and points the profiles that point at none but adopts nothing,
and its handling's receipt links to Home's answer for that profile, which
reads `ensured` once the profile points at Home's inbox, or a final status
saying why it never will.
[The private inbox](../../features/private-inbox.md) describes the whole
arrangement, and the request's contract under "Requesting it".

## Spaces

The home space maintains a managed list of spaces in
`defaultPattern.spaces`. An entry with a `did` opens that space, and its `name`
is only what it is called; two entries may share a name. Users
create spaces from the Spaces tab in the home pattern, which gives each new
space a random DID and adds its entry. Clicking a space link opens the space by
its DID. Opening a space never creates one; the one exception is the user's
own Home space, which is initialized on its first open (see
[Identity Matching](#identity-matching)). An entry is a label and a route and
grants nothing: the space's own access-control document decides who may use it.

## Agent Queue

The home default pattern holds the user's agent queue in
`defaultPattern.agentQueue`, a piece of
`patterns/system/agent-queue/agent-queue.tsx`. It is discovered with
`wish({ query: "#agent_queue" })`, a well-known home-space target. A hashtag
search does not find it, because under `scope: ["~"]` that search reads the
user's favorites only, and the queue is not a favorite.

The piece holds two things:

- `entries` - one `{ run, host }` entry per `AgentRun` record the user has
  submitted and not removed, across spaces and toolsheds. `cf agent remove`
  takes a finished run's entry off the queue and leaves its record where it
  is. The `agent` builtin adds an entry
  when a request commits, as an element addressed by the record's id
  (`elementById` and `addUnique`, the way favorites are keyed), so two requests
  indexed side by side land as two elements. `run` links to the record in the requesting space;
  `host` is the origin of the toolshed serving that space, carried beside the
  link because a link resolves a space and not the host that serves it.
- `agentRunner` - the user's registered runner:
  `{ host, tools, registrationId, registeredAt, lastClaimAt }`.
  `cf agent runner` writes it
  when it starts and refreshes it on every claim. It is owner-protected the way
  the profile's share-inbox pointer is: the only writer is the piece's
  `setAgentRunner` stream, and only the owner may send it. Cleanup names the
  process's `registrationId`, so a stopped process cannot clear a replacement
  registration. It holds no secret.
  It exists so a consumer can say that no runner is registered, and so the
  `agent` builtin can fail a request naming a tool the runner does not offer
  before the request is staged.

Home's **Agent runs** tab renders this queue beside Spaces, Favorites, Profile,
Self, and Chats. Each row shows its task, state, age, and available token usage.
Reported cost and estimated cost have separate labels; an unavailable estimate
shows the harness's withheld reason when supplied. Missing counters and costs
remain unavailable rather than displaying zero. Relative ages share a one-minute
clock from `#now/60`.

**Cancel** records `cancelRequestedAt` on the selected run. The row shows
"Cancellation requested" while the runner settles the request; the action does
not change the run's state or outcome. A terminal run has no Cancel action. When
no runner is registered, the tab explains that requests remain queued until one
starts. A queue with no entries shows "No agent runs yet."

A request made in a home space that holds no queue — its home pattern does not
exist, or is a version without the field — ends `refused`. Where the home
pattern is a version without the field, `wish({ query: "#agent_queue" })`
resolves to nothing; where there is no home pattern yet, a headless wish
resolves to nothing too, and any other resolves through the empty slot. A write
through that cell is refused with a `SpaceRootMissingError`. When the write is a
handler's and the refusal escapes the handler, the handler runs again once the
home pattern exists: a client runtime creates it, and a serving runtime waits
for the home space's own server to create it and link it.
[Built-in Targets](wish.md#built-in-targets) describes both.
[`docs/common/capabilities/agent.md`](../capabilities/agent.md) describes the
request side.

## Social-space collection

Home's `sharedSpaces` interface separates collection observations and offer
receipts from registration and membership commands. Patterns discover individual
roles through `#default/sharedSpaces/<role>` with `scope: ["~"]`; host consumers
use the narrow projections in `@commonfabric/home-schemas`. The backing catalog
keeps its stable identity, and the flat catalog fields remain aliases.

The **Social spaces** tab lists saved and archived looms, chats, and other kinds
without fetching their roots. Search and filters belong to the current session.
Archive puts a space away and restore saves it again; both compare the revision
the rendered control showed and leave space access unchanged. A space recorded
as deleted
([`shared-space-catalog.md`](../../features/shared-space-catalog.md#deleted-spaces))
appears under **Deleted**, with neither control. Unfamiliar states remain
visible in **Other states**. An unavailable collection has an explicit notice
rather than an empty list.
Ordinary space navigation opens a listed space using the runtime's configured
routing.

Home also records which of the person's profiles acts in each space, as part of
their membership in it: `sharedSpaceProfiles` holds one record per space, keyed
by the space's DID, naming the profile by its own space DID. A registration
that names a profile records it when Home records none for the space: a host
that joins a space or makes one social names the profile the person acts as,
and the share intake names the profile an offer's `toProfile` addresses. A new
record names one of the person's live profiles: one that is the person's
own, as "Profile" above says, and that is not retired. Home never replaces or
removes a record. A registration naming another profile, or one that is not
the person's live profile, registers the space all the same, records no
profile, and returns a `conflict` saying why; its offer's receipt says so too,
until a registration naming the profile again records it, which the share
intake sends once Home lists the profile as live. The record outlasts the
space's root and its entry, and archive and restore leave it. Like `retiredProfiles`, the stored document carries its
write contract itself, naming `registerSharedSpace` as its only writer. A
reader reads `sharedSpaces.profiles`, which says, for each space in the
catalog, whether Home records no profile for it, holds a record it cannot read,
or names a live, a retired, or a foreign profile, one that is not the person's
own when it is read; none of these is the default profile. It also lists, as
`live`, the spaces of the person's live profiles.

This collection is independent of the navigation list, routing hints, favorites,
and browser recents. See [the catalog interface](../../features/shared-space-catalog.md)
for its command payloads, observation states, privacy boundary, and completion
rules.

## Chat Manager

The home default pattern holds the user's FabriChat manager in
`defaultPattern.chatManager`, a piece of
`patterns/system/fabrichat/manager.tsx`. It is discovered with
`wish({ query: "#chatManager" })`, a well-known home-space target, and
satisfies the `ChatManagerOutput` contract
([FabriChat](../../specs/fabrichat/ChatManagerOutput.md)). Like the agent
queue, it is not a favorite, so a hashtag search does not find it.

It holds the user's index of chat rooms: `rooms`, every room they belong to and
haven't forgotten; `direct`, the direct room shared with each counterpart, by
principal; `requests`, the outcome of each request but a report that a notice
was delivered, which records none, a decided one for a limited time
([how long](../../specs/fabrichat/FabriChatManager.md#how-long-outcomes-are-kept));
`startOutcomes`, the outcomes of each session's own latest starts; and
`outgoingNotices`, the notices its requests produced for a client to deliver. It creates each room as the root
of a space of its own. Everything it holds is private to the user, as the home
space is.

Home's **Chats** tab renders it: the user's rooms, each a link that opens the
room as a page of its own, and the controls that start a direct or a group
chat. A page can also show it at its path in home's result, `chatManager`.

A home space whose system home pattern was set up before it held a chat manager
holds none until the home space is next opened, since nothing updates a piece
nobody opens, and the wish does not open it; a custom home pattern
([Custom Home Pattern](#custom-home-pattern)) holds one only if it says so.
Until then `wish({ query: "#chatManager" })` reports an error naming both
remedies, rather than resolving to nothing. A home space with no home pattern
yet holds no chat manager either, and the wish reports the same error there
without creating the home pattern.

Home hands the manager its shared-space catalog ([Shared-space
catalog](../../features/shared-space-catalog.md)), and the manager registers
there each room it creates, and each room a manager created that it accepts, as
a `fabrichat-room` entry. Its `rooms` is a view over the catalog: the saved
`fabrichat-room` entries, a room offered to the user and registered by the share
intake among them, and forgetting a room archives its entry.

## Custom Home Pattern

The home space's default pattern is the home experience itself — by default,
`/api/patterns/system/home/home.tsx`. A Home is created once, by whichever comes
first of: its user's first open; the home space's own server, which ensures the
root once server execution activates the space and its owner resolves; and the
first write by a handler on a client runtime through a cell a wish handed out
for a Home target, when the write's refusal escapes the handler (see
[Built-in Targets](wish.md#built-in-targets)). A read never creates one, a
wish's or a handler's.
On a serving runtime such a write is refused until the root exists, so under
server execution a user's first profile can be created only once their Home has
a root. From then on it owns account
data: profiles, favorites, navigation, the shared-space catalog and the private
inbox pointer. It is changed only in place, with `cf piece setsrc` on its root,
which retains that data. Nothing but those three creates the root of an
identity Home, and nothing replaces or unlinks it: root
recreation refuses a Home before stopping, unlinking or compiling anything,
whether the Home is absent, installed, or pointing at a target that cannot
currently be loaded, and the low-level link and unlink
refuse to replace or drop a root a Home holds.

To run custom Home source, open the Home once so it exists, find its root, and
update the root in place with the complete authored source and its tests. The
system Home exports no piece registry, so `cf piece ls` does not list its
root; the `#default` wish answers with the root's link without starting it:

```bash
# Run its automated pattern test
cf test ./my-home.test.tsx

# The Home space is the identity's DID; the root is the link the wish answers
cf wish '#default' -i ./my.key -a http://localhost:8000 \
  -s "$(cf id did ./my.key)" --select @

# Update the existing Home in place, retaining the tested source package. The
# wish answers with a relative reference, so the Home space is named here too.
cf piece setsrc -i ./my.key -a http://localhost:8000 \
  -s "$(cf id did ./my.key)" --cell <home-root> \
  --test ./my-home.test.tsx ./my-home.tsx
```

Write automated tests for new or changed home-pattern behavior. Repeat
`--test` for every authored test entry. Deployment packages and type-checks
the tests but does not run them, so run each entry with `cf test` first.
Compatible source changes retain the Home's owned cells; incompatible changes
require an explicit migration, rehearsed on a `cf space clone` first.

A Home updated with `setsrc` is detached: it records no origin, so the
automatic system-source updates pass it by, which is what a custom Home wants.
A standard Home should instead follow the system source, with the same
identity, host and Home space:

```bash
cf piece follow -i ./my.key -a http://localhost:8000 \
  -s "$(cf id did ./my.key)" --cell <home-root> system:system/home/home.tsx
```

That adopts the current system pattern and records the origin for future
updates (`runtime/cli/README.md`, "Following a piece source").

### A Home that will not load

There is no supported reset. A Home that misbehaves is repaired in place, and
the first step is to say which kind of trouble it is:

1. **The root's source will not load** — the browser shows the Home failing
   to start, or the in-place update reports that the stored source cannot be
   loaded for its compatibility check (the
   [stale source closure](../../development/debugging/gotchas/stale-source-closure-cfhelpers.md)
   gotcha is the common cause). Find the root with the `#default` wish as
   above. A standard Home rejoins the system source with `cf piece follow`,
   as above, so that it keeps receiving updates; a custom Home takes
   `cf piece setsrc` with its authored source and tests, with the same
   identity, host and Home space. Either command refuses when the old source
   cannot be loaded to compare against: rehearse the repair on a clone of the
   space (`cf space clone`, then `verify` and `reset`), and only then run the
   real one with `--dangerously-allow-incompatible-schema`.
2. **Storage is refusing every commit** — nothing in the space can be
   written, not only the Home, and the server's own health says so. That is
   not a Home problem; no operation on the root helps, and the fix is on the
   server (a restart of the engine serving the space). Do not touch the root.
3. **Neither** — the root loads and commits land, but the Home is wrong.
   That is a bug in the Home pattern or its data, and is fixed as one.

A Home that is truly unrecoverable has no supported path. The only low-level
option, a direct write clearing the space cell's `defaultPattern` followed by
a first open, is not an account operation: it loses profiles, favorites,
navigation and the catalog, and it leaves every outside record that named the
old Home (loom's inbox binding, lobby entries) pointing at the wrong profile.
Until a recovery contract that carries those forward is designed, that call is
the platform owners', not an operator's.

### Identity Matching

The home space DID equals the user's identity DID. This means **the CLI identity
must match the browser identity** for a source update to affect what the
browser displays.

That equality is also the ACL genesis authority. When the home space has no ACL
document and no history, remote storage opens a temporary session with the same
identity and writes `{ [homeSpaceDid]: "OWNER" }` before returning the normal
session. A home space that has history but no ACL document is opened as it
stands: the memory server grants a space's own DID OWNER only while the space
has no history, so its user cannot claim it, and it stays public under the
temporary compatibility rule, like a named legacy space with no ACL document,
until an operator gives it one with `cf acl set`, as a memory service identity.

For local development, prefer one shared PKCS8/PEM key imported into the browser
and exported through `CF_IDENTITY` for CLI commands. The browser login screen has
an `Import CLI Key` option for this workflow. See
[`docs/features/shared-identity.md`](../../features/shared-identity.md).

The browser shell derives identity from a mnemonic via
`Identity.fromMnemonic()`, while `cf id derive` uses
`Identity.fromPassphrase()`. These are different algorithms — the same input
produces different DIDs.

To share identity between browser and CLI:

```bash
# 1. Create a mnemonic in the browser (login/register screen)
# 2. Export a matching CLI key with `cf id from-mnemonic`, reading the phrase
#    from a file (`-- <file>`; or `-` for stdin) so it stays out of shell
#    history and the process list:
deno run -A runtime/cli/mod.ts id from-mnemonic -- phrase.txt > ./browser.key

# 3. Update the existing Home in place, retaining the tested source package
cf piece setsrc -i ./browser.key -a http://localhost:8000 \
  -s "$(cf id did ./browser.key)" --cell <home-root> \
  --test ./my-home.test.tsx ./my-home.tsx
```

Note: `cf id derive <passphrase>` will NOT produce the same identity as the
browser — it uses `Identity.fromPassphrase()`, whereas browser mnemonic login
and `cf id from-mnemonic` use `Identity.fromMnemonic()`. Use `from-mnemonic` to
get a PKCS8 key that matches the browser's identity.

## Default App URL

The `defaultPattern.defaultAppUrl` setting controls which pattern is used as the
default app when creating new spaces. When `PiecesController.ensureDefaultPattern()`
runs for a non-home space, it reads this value from the home space. If set, the
custom URL is used; otherwise it falls back to
`/api/patterns/system/default-app/default-app.tsx`.

This enables users to maintain personal forks of the default app pattern (e.g.,
`default-app-ben.tsx`) with different features or configurations.

## How Default Patterns Work

Both the home pattern and the default app pattern follow the same mechanism:

1. When a space is opened, `PiecesController.ensureDefaultPattern()` checks if
   a `defaultPattern` piece already exists on the space cell. Through
   `RuntimeClient.getSpaceRootPattern()`, which is how the shell opens a space,
   a space whose genesis reserved no root, and which has none, gets one only
   from an open that runs the root (`start` true) by an identity that owns the
   space, as its Home or as an `OWNER` in its access list. For such a space,
   the open of any other principal the space admits, and any read with `start`
   false, returns `undefined` and writes nothing, so a visitor never puts a
   root in someone else's space. A principal the space refuses gets that
   refusal instead, whether or not the space has a root. An open of a DID no
   space answers to, other than the identity's own Home, throws
   `SpaceNotFoundError` and creates nothing. A space whose genesis
   reserved its root, as a profile's space does, gets that root from the run of
   its creator's `inSpace(..., { root: true })` call
2. If not, it creates one:
   - **Home space** (`space === userIdentityDID`): uses
     `/api/patterns/system/home/home.tsx`
   - **Profile space** (explicit profile creation path): uses
     `/api/patterns/system/profile-home/profile-home.tsx`
   - **Other spaces**: reads `defaultAppUrl` from the home space; falls back to
     `/api/patterns/system/default-app/default-app.tsx`

   A client that replicates views under server execution, as the shell does,
   creates no root from the home or default app source. It waits until the
   serving runtime links one, so the browser compiles neither Home nor the
   default app. That runtime creates the root from the same source once the
   space is active and it can resolve the space's owner. Until then it skips
   the space, and it tries again when an access list is committed, which for
   a new Home is the one its first session writes. A `defaultAppUrl` that
   names any other source is one the serving runtime does not read, so a root
   from it is still created by the client
3. The pattern is compiled, run, linked as `spaceCell.defaultPattern`, and its
   source URL is stamped as `patternSource` for future updates
4. `recreateDefaultPattern()` replaces a non-Home root, and refuses an identity
   Home, absent or present, which is created as
   [Custom Home Pattern](#custom-home-pattern) describes and updated in place.
   A URL-based pattern stamps `patternSource`; a custom `RuntimeProgram`
   remains untracked by the URL updater and may carry a separate repository
   locator
5. Before an existing eligible root starts, it is reconciled in place. A root
   with stored `patternSource` tracks that source. A pre-provenance root is
   admitted only when its stored `{ identity, symbol }` exactly matches the
   current official entry's advertised content identity for that space;
   otherwise it remains pinned. The exception is a sourceless root the current
   runtime explicitly cannot load: it is replaced by the current system root,
   and its displaced identity is recorded for recovery. Repository-pinned
   sourceless roots always remain pinned.


Runtime internals (ACL initialization, PiecesController home-space detection)
are
documented in [docs/features/home-space-internals.md](../../features/home-space-internals.md).
