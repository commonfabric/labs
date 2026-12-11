# FabriChatManager

`FabriChatManager` is an implementation of
[`ChatManagerOutput`](ChatManagerOutput.md), which states everything a chat
manager does: where it lives, what its indexes mean, and what each request does.
This document says how this implementation does it.

## Where it lives

`FabriChatManager` is a field of the home pattern
(`patterns/system/home/home.tsx`), which is what gives each user exactly
one. The home target `#chatManager` resolves to that field. The spelling follows
the camel case of the other multi-word targets (`#learnedSummary`,
`#pieceRegistry`, `#profileName`).

Adding the target takes the same steps `#agent_queue` took: the field and child
piece in `home.tsx`, a case in `getResolutionKind` and in
`resolveHomeSpaceTarget` (`runtime/runner/src/builtins/wish.ts`), tests beside
each, and a row in the built-in targets table of
[`wish`](../../common/conventions/wish.md) and in
[`HOME_SPACE.md`](../../common/conventions/HOME_SPACE.md).

## State

The manager keeps `direct`, `requests`, `outgoingNotices`, and
`roomMembership` in the home space. `rooms` is derived per user from those
membership records and the user's shared-space catalog, Home's, which Home
hands the manager
([`shared-space-catalog.md`](../../features/shared-space-catalog.md)), and from
nothing else: deriving it reads no room. Every link to a room the manager
stores, in `roomMembership`, `direct`, `requests` and `outgoingNotices`, is
declared a handle with nothing behind it (`Cell<unknown>`), so a read of any of
them, Home's own sync among them, keeps the link and loads no room. The
manager's `[UI]` is where a runtime serving the home space does load a room:
each row of the Chats list binds a link to its room, the memory server's
traversal of the rendered rows follows that link into the room's space and
reports it, and a serving runtime loads what is reported
([session sync payload](../memory-v2/04-protocol.md#423-session-sync-payload)).
So the home space's serving runtime holds each listed room's root document,
with the schema documents that arrive with it, and, until a derivation reads
the room, none of the room's other documents. A runtime that isn't serving
loads a room when one of its reads reaches the room. The
derivations that read rooms, `people` from the listed rooms' rosters, for a
session that has sent `askForPeople`, and the notices with nothing left to
tell from each notice's room's roster, first
re-type the links to `ChatRoomLink`, which declares each room's `participants`,
a link to its roster; nothing else
reads them. `outgoingNotices` leaves those notices out in a derivation of its
own, which also leaves out a notice of a room the catalog says is deleted, and
which reads no room, so that a change to the catalog, such as a new room,
derives the list again without reading any notice's room. Each notice's room
is read in an instance of its own per notice, so a room the reader can't read,
such as one whose access list no longer names them, holds back only its own
notice's answer, and that notice stays listed. Since those instances read no
catalog, each asks the memory server whether its notice's room's space is
deleted, which opens that space; a notice of a room the catalog marks deleted
is dropped from what the manager stores by its next request naming a room, so
that its instance stops asking. `people` re-types each link where it reads
that room's roster, in an instance of its own per room, which runs only once
the session has asked: until then the rooms list `people` is drawn from is
empty, so a session that hasn't asked runs no instance and reads no roster.
Each notice's instance re-types its notice's room the same way. Each
instance's argument holds the handle, so no list the manager stores types a
room as more than a handle; a reader that syncs such a list would walk into
every room it names.
The roster instances each run by their room's link, so a room listed,
forgotten, listed again or adopted from the catalog starts or stops its own
instance and leaves every other room's as it was, and telling the rooms apart
reads nothing behind their links.
The notices' instances run over the notices in the order the manager stores
them, so a notice dropped moves the instances of the notices after it.

The manager wishes for `#profile` twice. The user's wish, stored per user,
supplies the profile `rooms`, `people` and `outgoingNotices` are derived from.
`rooms` and `outgoingNotices` are the user's; `people` is derived per session,
since whether it lists anyone is the session's own. A second wish, declared
`PerSession`, supplies the profile each session finds for itself: whether the
start controls are disabled, the chat address the rendering shows, and the
profile each act is taken as are derived from it, each per session. A session
whose wish finds no profile, or fails, writes that into its own instance of the
second wish, never over the one another session of the user reads (see
[`ChatManagerOutput`](ChatManagerOutput.md#scopes)).

Each saved membership lists its room, with what its handler recorded: the
room's kind, from its `about`, a direct room's counterpart, verified as the
room's labeled creator, and that person's profile when the handler knew one
(the profile a start named, or the creator's first profile on the room's
roster), its `since` and opaque `revision`, and its title as the handler last
read it. A standalone room's catalog membership remains
authoritative: its current catalog state and revision govern listing and
forgetting, as `effectiveMemberships()` applies them, even when a container
declares it. Catalog restoration supersedes an older room tombstone; catalog
archive or removal supersedes a saved room record. A record's optional
`catalogRevision` remembers that authority across catalog removal. A
container's conversation is listed by its membership, whose `container` links
the root declaring it; forgetting it never archives its container. Archiving
the container in the catalog does leave the conversation out: a conversation
its container's membership governs, which no standalone catalog entry does,
is not listed while the catalog's entry for its container's space, the space
the `container` link names (`spaceOfLink()`), is `archived`, and is listed
again once that entry is restored. The manager writes nothing either way, so
the membership and its revision stand as they were, a conversation forgotten
before stays forgotten, and joining the conversation while its container is
archived, by a visit, a message or an explicit join, lists nothing. A catalog
with no entry for the container leaves the conversation listed, since an entry
removed and one never registered read alike. An archive that never reaches the
catalog, such as one a client keeps in its own records, leaves the
conversation listed too. Rooms are compared by their links, which a
membership holds as its handler resolved them, so a comparison resolves
nothing; a standalone room is listed once for its space, which holds no other.
Clients pass the revision back unchanged to `forget`.

Joining a record-backed standalone room registers its own space even when a
container declares it, and records a membership of it, as creating or
accepting a standalone room does, so a deleted room is listed under
`deletedRooms` by its record.

The manager's rendering labels each listed room with its entry's `title`, or,
for a direct room with no title, with its counterpart's principal, as the entry
holds it, shortened for display by `shortDid()`
(`patterns/system/social-space/short-did.ts`). Labeling the rooms reads nothing
but their entries, so it opens no room's space and no profile's (see the
[implementation status](README.md#access-and-principals)). A standalone room's
catalog entry holds its title too, as a display hint for readers of the
catalog. Registration takes the room's title, whatever its kind. Whenever the
manager handles `accept` or `joinRoom` for a room, it reads the room's `about`,
and its `messages.count` and `messages.newestAt`, and brings the title the
room's membership holds, and the catalog entry's (`retitleSharedSpaceIn()`),
and the membership's `activity`, up to the room's where they differ, moving
neither its revision nor its membership. That is all a join of an
already-listed room reads of the room, and it writes only on a mismatch. The
one exception is a `joinRoom` marked `messageAct`, which a room sends with
every message and reaction: none of those changes the title, so the manager
reads nothing of the room for one. A message's carries its `activity`, which
the membership takes where it differs, so the user's own messages keep their
entry current while reading no room. A room marks every join it sends for a
write in it, a message, a reaction or a retitle, `ifListed` (a `messageAct`
join counts as one whether or not it says so): such a join brings a room the
user's chats list up to date, and does nothing at all for any other, so
writing in a room the user reached by its link, or forgot, leaves it unlisted
or forgotten. The member who retitles a room tells their manager at once,
where their chats list it; another member's entry follows on their manager's
next
event for that room other than a message or a reaction: their own retitle, an
acceptance, a client's `joinRoom` when they open it, or the `joinRoom` their
host sends for a notice in their share inbox that the room changed. Another
member's message reaches it the same way, or with the user's own next
message. A join naming such a `notice` marks it acted on in the catalog's
`notices`, in the same transaction, and does nothing at all for a room the
user's chats do not list as saved, so it never restores a forgotten room or
records a membership.

### Adopting the catalog's rooms

A room the catalog lists saved with no membership, as a catalog kept before
memberships were recorded lists one, or a container whose chat nobody has
joined, is not listed. The host adopts each one, at Home's bring-up, after the
rest of Home's housekeeping has started (`adoptCatalogRoomsOf()` in
`runtime/piece/src/ops/adopt-catalog-rooms.ts`): it vets the space as a visit
does, and sends the manager's `joinRoom` for the room the space declares,
under a request id naming the entry and its revision, so the manager records
the outcome, a membership or a refusal, once per revision. A user who saved a
room has joined it, so the room is listed as a visit's join lists it. A
space that declares no room, or that vetting refuses, is sent a `joinRoom`
naming no room, which the manager refuses without reading anything, and which
keeps the entry from being tried again until it changes, or until the manager
discards the refusal
([how long outcomes are kept](#how-long-outcomes-are-kept)), after which the
next bring-up tries it once more; a visit to the room still joins it. An
entry whose vetting fails otherwise is tried again at a later bring-up, and
holds back no other entry. A membership adopted this way
keeps the catalog entry's admission time as its `since`, so the room keeps its
place in the list. The manager's handling of the join writes only Home's
records and sends the room no event, so adopting starts no room's piece; the
user is listed on the room's roster by whoever offered them the room, or by
their own visit to it. The host adopts five entries at a time, and after each
five asks for the release of the documents nothing reads, so what vetting
loads from the rooms' spaces is bounded by the five rather than by the
catalog. Once every entry is adopted, adopting reads only Home's own records.

`direct` holds one entry per counterpart, including forgotten rooms, for direct
rooms this manager created or accepted. `openDirect` finds a direct room there
and restores its membership. A room found there that has a notice for its
counterpart still waiting in `outgoingNotices`, since the room was offered them
nothing, is offered to them, as step 3 of [creating a room](#creating-a-room)
offers a new room, once a request names a profile of theirs. The offer puts
them on the room's roster by that profile, wherever it points, and
`outgoingNotices` leaves the notice out from then on; the user's next join of
the room drops it. A counterpart the room's roster already lists has joined
the room, is offered nothing, and has their notice dropped. A room another
manager created and offered the user is there too once the host's share
intake accepts it on the user's behalf. `rooms` can also hold a second direct
room with the same counterpart, after crossing creations.

`direct`'s entries, and the entry a `done` outcome in `requests` carries, hold a
room as `FabriChatRoom.inSpace(…)` returned it at creation, or as `accept` was
sent it, while `rooms` holds it as its space's root, as that `wish` finds it:
the two links differ, and resolve to the same room, so a reader compares room
links with `equals()`, which compares what they resolve to, never by space or
by the links themselves.

The handlers write the catalog. Creating a room, or accepting or joining one a
manager created, registers the room's space (`registerSharedSpaceIn()`),
forgetting a room archives its entry, at the revision the request names, and
finding a direct room again, or accepting or joining a room, restores its entry
if it was archived (`changeSharedSpaceMembershipIn()`), except that an
acceptance made on the user's behalf, with `keepArchived`, leaves it archived.
`joinRoom` shares `accept`'s handling, with two differences: a join is always
the user's own choice, so it restores an archived entry whatever it says of
`keepArchived`, and it lists a direct room this user created, which `accept`
refuses, without changing `direct`. A join marked `ifListed` takes neither
handling for a room the user's chats don't list as saved: it lists nothing and
restores nothing. A join of a room the catalog keeps as saved
that names no `requestId` changes no membership and records nothing; it brings
the entry's title up to the room's, as described below, unless it is marked
`messageAct`. A room offered to the
user is registered by the host that vets the offer (see [first
contact](#first-contact)). Accepting or joining a container's declared chat supplies `container`, a link
to the root declaring it. The manager checks that its `chatRoom` resolves to
the requested room and records individual membership without registering the
container as a standalone room. `keepArchived` preserves an archived individual
entry too. A room's successful message or reaction supplies this declaration
when its space's root names that room. A manager given no catalog keeps one of
its own.

Creating a room also adds this user's profile to the room's participants,
through the room's `addParticipant`, from an event of its own that follows.
Offering a new room to a member adds that member's profile the same way (see
[first contact](#first-contact)). Accepting or joining a room writes nothing in
the room's space and needs no profile: a member offered the room by a profile
is on its roster already, and a host lists a member the roster misses when
they open the room
([`private-inbox.md`](../../features/private-inbox.md#joining-a-space-the-user-visits)).

### How long outcomes are kept

Every outcome the manager records in `requests` is dated with the handler
clock's reading, as `at`. Each time it records one, by any act, it sends an
event of its own (`pruneOutcomes`) that discards each `done` or `refused`
outcome dated more than fifteen days before (`OUTCOME_RETENTION_NSEC` in
`manager.tsx`), and, of those left, all but the latest 200 with the new one
among them (`OUTCOME_COUNT_CAP`): the earliest dated go first, and among
outcomes dated alike, the greatest ids. The new one is never discarded. The
outcome of a catalog entry's adoption, under the adoption request id for the
entry the catalog holds at its current revision (`marksAdoption()`), is not
counted, and is discarded only by age: it marks the entry tried, and an account
with more such entries than the count would otherwise discard its markers, and
every other outcome, as each bring-up tried the entries again. An outcome under
an id of that form that marks no entry the catalog holds, at a revision it no
longer has or for a space it doesn't list, is counted like any other, so the
outcomes left uncounted are at most one per catalog entry. Discarding reads the
catalog for that. An outcome it finds undated is dated then, so it is kept for
fifteen days from that event, unless the count discards it at once; for such an
outcome, `at` is when it was found. A `pending` outcome is neither dated nor
discarded. So `requests` holds at most a little over 200 outcomes besides
adoptions', and two records apart by more than fifteen days leave none of the
earlier's outcomes behind. Discarding reads every outcome, and an outcome
recorded from labeled data carries that label, so it runs apart from the act
that sent it: a start that read every outcome would be held to each one's label,
and refused its write into the new room's space.

What reads a discarded outcome reads it as never recorded. A start sent again
under its id starts afresh, as
[`ChatManagerOutput`](ChatManagerOutput.md#facts) says. A room's add whose
verdict is discarded shows no `delivery` again
([`ChatRoomOutput`](ChatRoomOutput.md#facts)). A catalog entry whose adoption
refusal is discarded, fifteen days after it was recorded, is tried again at
the next bring-up ([adopting](#adopting-the-catalogs-rooms)), and its refusal
recorded anew.

Each start's outcome is also shown to the session that sent it, in that
session's `startOutcomes`, which holds the latest sixteen
(`START_OUTCOMES_KEPT`), each a copy of the outcome as recorded. The start
sends it there in an event of its own (`listStartOutcome`), which runs as the
session that sent the start, so that no start reads the outcomes listed
before it, for the same reason. A start sent again under an id already
decided changes nothing else, and is shown its outcome again, so a session
that resends a start learns its outcome there while `requests` keeps it; a
refusal shows the recorded reason, which for a counterpart that is no
principal leaves out the text the session sent.

## Creating a room

`openDirect` (when it finds no room with the counterpart) and `createGroup`
create a space for the conversation, with the room as its root, in four steps:

1. Create the conversation's space, with only this user granted (OWNER), and
   instantiate `FabriChatRoom` there with its `about`, as the space's root, in
   a space that declares itself a `fabrichat-room`
   (`inSpace(undefined, { grants, root: true, spaceKind: "fabrichat-room" })`).
   The room is then a social space in its own right: opening the space shows
   it, and it keeps the space's participants itself.
2. Grant each other member OWNER on the room's space, by principal, so any
   member may add others.
3. Offer the room to each other member whose profile the request names,
   through each distinct share inbox their profiles point at, once per inbox,
   even an inbox profiles of more than one member point at, and add each of
   those members to the room's participants, once, by the first profile the
   request names for them, wherever it points. Add a notice to
   `outgoingNotices`, for a client to deliver, for each other member the
   request names only by principal. Offers and notices alike are made by
   events of their own that follow the room's creation: one adds the members
   and queues the notices, reading no inbox pointer, and a second reads the
   pointers and sends the offers, writing nothing else. A notice is added to
   the manager's own records, which can carry their owner's `PersonalSpace`
   label as the catalog can, and a profile's inbox pointer can carry a label,
   such as its owner's `PersonalSpace`, that neither the room's space nor
   this user's records admit, so where a profile points decides nothing either
   of them holds. A member whose profiles point at no inbox that takes offers
   is sent nothing, and nothing records that.
4. Record the entry in `rooms`, and in `direct` for a direct room, register the
   room's space in the user's catalog, and mark the request `done`. The
   registration, like adding this user to the room's participants, is an
   event of its own that follows the room's creation, so the catalog is read
   apart from it: a transaction's writes are held to the labels of everything
   it reads, and the catalog can carry its owner's `PersonalSpace` label,
   which the room's space doesn't admit. Both wait for the space's name to
   resolve: the run that sees the name pending is discarded and run again, and
   its sends could still be delivered.

Each step is recorded under the request's `requestId` as it completes, which is
how a repeated request resumes where the last attempt stopped instead of
creating another room. A pending `openDirect` is also recorded under its
`counterpart`, which is how a second `openDirect` for the same person finds it
and resumes it. Step 1 writes the room's `about` from this user's handler, which
is what labels it `authored-by` this user.

The manager's rendering composes a group in a draft of the session's own: a
title, members typed as chat addresses, and members picked from `people`, one
control per person, which picks the first profile `people` lists for them, from
the newest room whose roster holds one. The picker lists them from
`askedPeople`, once the session's "Add people from your chats" control has sent
`askForPeople`, so rendering the manager reads no room's roster until someone
opens it. Creating the group names the picked profiles as `createGroup`'s
`profiles`, so each picked person is offered the room, and empties the draft.

Someone a user adds to a room later is told of it through `offerRoom`, which
the room's `addMember` sends once it has granted them access. It runs as an
event of its own, after the add has committed, and offers the room through the
same steps as step 3: through the profile the add named, or, for an add naming
only an address, through the profiles attesting that person that the roster of
the user's direct room with them lists, and then the room's own roster, from
an event of its own like step 3's, so that its own transaction reads no inbox
pointer. The rosters are read in an event of their own (`offerMember`), whose
links to the two rooms are typed as rooms where the manager's records hold
them as handles; it reads no other room, so a person the user knows only from
another group room is not found. That event records `noticed` under the
request's id for a person with no profile found for them, and `offered` for
anyone else, wherever their profiles point. The room reads it back as the
add's `delivery`.

## Prerequisites

- **Creating a private space from a pattern**: the same as the room's (see
  [`FabriChatRoom.md`](FabriChatRoom.md#prerequisites)).
- **A principal from a profile.** A client that starts a direct room from a
  person's profile needs that profile's principal, since `openDirect` and
  `createGroup` take principals. Whose own profile a profile is,
  `profileOwnerOf(profile)` reads, by the rule every reader of a person's
  profiles applies
  ([whose own profile a profile is](../../features/principal-of.md#whose-own-profile-a-profile-is)).
  A social space's member set pairs each principal with a profile (see [social
  spaces](README.md#social-spaces)), so starting a conversation with someone
  found in one needs nothing more.

### First contact

A notice has to reach a principal who may share no space with the sender. Its
route is the recipient's profile share inbox: a profile's `inbox` field
(`inbox.piece`, `patterns/system/profile-home/profile-home.tsx`) points at an
inbox piece in a space of its own. That is either the private inbox the
recipient's Home creates ([the private inbox](../../features/private-inbox.md))
or another share inbox the profile points at, and both take the same offer
envelope. Any principal may write to the inbox's space, and its offers are
labeled readable by the owner alone, a label that binds only an honest runtime.
When a request names a member's profile, as `openDirect` does with its `profile`
and `createGroup` with its `profiles`, step 3 offers the
room there, in that envelope, from an event of its own that follows the room's
creation, since the offer names the room's space (see
[`ChatManagerOutput`](ChatManagerOutput.md#offers)). The first of its two
events adds the member's profile to the room's participants, through the
room's `addParticipant`, before they have opened the room, whose space already
grants them OWNER, and the second reads the profile's `inbox`, which neither
the creating transaction nor the first event reads. The recipient's host reads the offer and vets it before it registers
the room's space in the recipient's Home catalog ([the share
intake](../../features/private-inbox.md#the-share-intake)). Once the host has
registered a new entry for the room, it sends the room to the recipient's own
manager's `accept`, with `keepArchived`, so their manager records it as an
acceptance from the room would, in `direct` for a direct room unless `direct`
already holds a room with its creator, and adds their profile to the room's
participants, which already list them. A member the
request names only by principal is offered nothing, since the manager has no
profile to reach their inbox through. A space's access list can admit any
writer, but that is the `"*"` grant a room has only when its creator makes a
group joinable by its link, and then its address, sent some other way, is the
notice.

That is why step 3 hands a notice for each member named only by principal to
a client through `outgoingNotices` (see
[`ChatManagerOutput`](ChatManagerOutput.md#delivering-notices)). A member named
by a profile gets no notice, wherever the profile points, even at nothing the
event sending the offer can send to (see
[`ChatManagerOutput`](ChatManagerOutput.md#offers)), and the offers to the
request's other members stand. Nothing tells the sender whether the offer
arrived. Once offers
deliver end to end, the manager can deliver notices itself.
