# FabriChat

This directory describes the four patterns FabriChat is made of, and what they
require of the runtime and of the programs that use them. [Implementation
status](#implementation-status) says where they are built, and where the build
departs from this design.

## Quick links

- Patterns:
  - [`FabriChatRoom`](FabriChatRoom.md): one conversation.
  - [`FabriChatManager`](FabriChatManager.md): each user's index of rooms.
  - [`FabriChatPlacement`](FabriChatPlacement.md): a room placed in a container.
  - [`FabriChatAdapter`](FabriChatAdapter.md): a placement's rendering.
- Contracts, named for their roles:
  - [`ChatRoomOutput`](ChatRoomOutput.md): what a room offers.
  - [`ChatManagerOutput`](ChatManagerOutput.md): what `#chatManager` resolves
    to.
- Records a room holds:
  - [`ChatMessage`](ChatMessage.md)
  - [`ChatMessageList`](ChatMessageList.md): a room's messages: facts, the
    newest, its threads, and a session's windows onto them.
  - [`ChatMessageWindow`](ChatMessageWindow.md): a run of a room's messages
    that a session opens.
  - [`ChatReply`](ChatReply.md): the thread a message joins, the message it
    quotes, and where it's shown.
  - [`ChatThreadSummary`](ChatThreadSummary.md): a thread's title, reply count,
    latest reply time, and newest messages.
  - [`ChatReaction`](ChatReaction.md)
  - [`ChatRoomAbout`](ChatRoomAbout.md)
  - [`ChatRoomPolicy`](ChatRoomPolicy.md): a room's policy, stated correctly.
  - [`ChatProfile`](ChatProfile.md): the part of a profile the room reads.
- Records a manager holds:
  - [`ChatIndexEntry`](ChatIndexEntry.md)
- [Requirements on clients](clients.md)

## Purpose

FabriChat is a chat among people, each identified by their own profile, where
every message and reaction is attested: the runtime labels it with the principal
who wrote it, and the write is admitted only from a reviewed surface.

As a single piece, a conversation lives wherever that piece lives. That is the
wrong shape once a conversation can appear in more than one place. A one-to-one
conversation with a particular person should be _one_ conversation, whichever
container space it is shown in. Showing it in three places must not create three
conversations. So the conversation, the index that finds it, and the places that
show it become four patterns:

- **The room** ([`FabriChatRoom.md`](FabriChatRoom.md)) is the conversation. It
  is the chat of a social space whose members are the conversation's members:
  a space created for the conversation, whose root the room is, or an existing
  social space. It holds the attested history, messages and reactions. Who is
  in the space is the space's business: its access list decides, and its root
  lists its participants, as a room that is its space's root does itself.
- **The manager** ([`FabriChatManager.md`](FabriChatManager.md)) is a singleton
  in each user's home space. It finds the rooms that user belongs to, in
  particular the one direct room they share with a given person, and it creates
  new rooms.
- **The placement** ([`FabriChatPlacement.md`](FabriChatPlacement.md)) is one
  room placed in some other space, a container that displays chats. It holds a
  link to the room, has no rendering, and offers a `[VIEWS]` group: what the
  placed chat holds, and what the viewer may see of it. It is what a client that
  draws natively reads.
- **The adapter** ([`FabriChatAdapter.md`](FabriChatAdapter.md)) renders one
  placement for hosts that render VDOM. A container holds the adapter, which
  links to its placement.

[`clients.md`](clients.md) states what a separate program that uses these
patterns must do, and must not do. That applies especially to a program that
draws chats with its own toolkit instead of rendering the patterns' `[UI]`.

```text
  home space (per user)        room space (per conversation)
  ┌───────────────────┐        ┌───────────────────────────┐
  │ FabriChatManager  │ links  │ FabriChatRoom (the root)  │
  │  index of rooms   ├───────►│  messages, reactions      │
  │  direct: by person│        │  members (access list)    │
  └───────────────────┘        └───────────────────────────┘
                                   ▲                ▲
                           link    │                │  link
  container space A ───────────────┘                └─────── container space B
  ┌────────────────────┐                            ┌────────────────────┐
  │ FabriChatPlacement │                            │ FabriChatPlacement │
  │   ▲ link           │                            │   ▲ link           │
  │ FabriChatAdapter   │                            │ FabriChatAdapter   │
  └────────────────────┘                            └────────────────────┘
```

## Status and interpretation

The key words **MUST**, **MUST NOT**, **SHOULD**, **SHOULD NOT**, and **MAY**
are normative. Where this design depends on something the runtime does not yet
provide, the document says so, under the heading "Prerequisites".

## Reading order

1. [`FabriChatRoom.md`](FabriChatRoom.md): the conversation, its record, its
   writers, and its membership.
2. [`FabriChatManager.md`](FabriChatManager.md): the per-user index, direct-room
   lookup, and room creation.
3. [`FabriChatPlacement.md`](FabriChatPlacement.md): a room placed inside
   another space, and what a viewer may see of it.
4. [`FabriChatAdapter.md`](FabriChatAdapter.md): rendering a placement for hosts
   that render VDOM.
5. The contracts: [`ChatRoomOutput.md`](ChatRoomOutput.md) and
   [`ChatManagerOutput.md`](ChatManagerOutput.md), named for the roles rather
   than the patterns that fill them.
6. The records a room holds: [`ChatMessage.md`](ChatMessage.md),
   [`ChatMessageList.md`](ChatMessageList.md),
   [`ChatMessageWindow.md`](ChatMessageWindow.md),
   [`ChatReply.md`](ChatReply.md),
   [`ChatThreadSummary.md`](ChatThreadSummary.md),
   [`ChatReaction.md`](ChatReaction.md), [`ChatRoomAbout.md`](ChatRoomAbout.md),
   [`ChatRoomPolicy.md`](ChatRoomPolicy.md), and
   [`ChatProfile.md`](ChatProfile.md), the part of a person's profile the room
   reads.
7. The record a manager holds: [`ChatIndexEntry.md`](ChatIndexEntry.md).
8. [`clients.md`](clients.md): the requirements on a separate program that uses
   FabriChat, including one that renders natively.

## Terms

- **Room.** One conversation: a `FabriChatRoom` piece, the chat of a social
  space, which is either created for it, with the room as its root, or an
  existing one.
- **Member.** A principal the room space's access list names, with an entry
  of its own at READ, WRITE, or OWNER. The list's `*` entry names no one, so
  it makes no one a member, though whoever it admits can use the room as its
  level allows. A member with READ reads only the newest messages; WRITE or
  OWNER is needed to act. Who is a member changes through the space's own
  tools, such as the CLI's `cf acl`, and, for a group room in a space of its
  own, through the room's add control.
- **Direct room.** A room created for exactly two members, found by the manager
  from either member's side by the other member's principal.
- **Group room.** Any other room. Two group rooms can have the same members.
- **Container.** A space that shows chats among other things, such as a space
  whose root is the `loom` pattern (`patterns/system/loom/`). A container
  may name its own chat, a room in its space, as the `loom` pattern's root
  does with its `chatRoom` link, and its `ensureChatRoom` creates that room,
  with no panel showing it.
- **Placement.** One room placed in a container: a `FabriChatPlacement` piece in
  the container's space, holding a link to the room. It has no rendering.
- **Adapter.** A `FabriChatAdapter` piece that renders one placement for hosts
  that render VDOM. A container holds the adapter.
- **Social space.** A space with more than one member or participant
  ([glossary](../../common/concepts/glossary.md#social-space)), whose root
  lists its **participants**: the profiles members contributed by joining the
  space. A room's space is a social space, and so is a container that more than
  one person uses. See [Social spaces](#social-spaces).
- **Client.** A program that reads and writes FabriChat on a person's behalf:
  the shell, or a separate application embedding the runtime.
- **Reviewed surface.** The part of a rendering whose gestures the runtime
  admits as the person's own act (`TrustedActionWrite`, in [the CFC authoring
  contract](../ts-transformer/cfc_authoring_contract.md)).

## Decisions

1. **A conversation lives in a social space**, as that space's chat (decision
   7). A container shows a room by linking to it, never by copying it. A link
   carries its target's label across the space boundary, and copied bytes do not
   ([cross-space integrity](../cfc-cross-space-integrity.md), §1).
2. **Membership is the room space's.** Its access list decides who can read and
   write, and its root lists the profiles its participants contributed, which
   for a room in a space of its own is the room itself. The room keeps no
   membership beyond that list.
3. **History is attested.** Messages and reactions are `AuthoredByCurrentUser`
   and `TrustedActionWrite`, each an object pushed onto a list and so a
   document of its own, identified by its cell. A message's sender can edit or
   delete it, each change recorded in place, and no one else can. A message
   can be obliterated, by an OWNER curating the room where its policy allows
   it, or by either person in a direct room for their own messages, leaving
   only an attested tombstone. A reaction is removed only by its own reactor,
   or goes out of reach with its message.
4. **Each user has one manager, in their home space**, found with a well-known
   `wish` target. A user's index of conversations is private to that user.
5. **A direct room is keyed by the other member's principal**, not by a profile.
   A person can have several profiles, and one conversation with a person must
   not split along them.
6. **Creating a conversation is an outward act.** It is admitted from a
   reviewed surface, like a send. Changing who is in a conversation's space is
   the space's business, through its own tools.
7. **Every conversation is a space's chat.** A room's membership is its
   space's membership by construction, with nothing to keep in step. A direct
   or group conversation gets a space created for it, whose root is the room: a
   social space in its own right, which lists its participants itself, and
   which declares itself a `fabrichat-room`
   ([space kinds](../../features/space-kinds.md)). A space that already exists,
   such as a container, can have its own chat too, and keeps its own root. A
   room can be part of any other social space as well, through a placement and
   an adapter, and there the other space's root stays the root.
8. **Clients send to the room directly.** Neither a placement nor an adapter
   relays a send. A reviewed gesture reaches the room's own writer, so the
   room's write policy names only the room's own surfaces.
9. **The protocol surface is UI-free.** The contracts, and the records they
   offer, hold data and take requests. None of them carries rendering state,
   such as a draft, a reply being composed, or a scroll position: that belongs
   to whatever draws the chat.

## Social spaces

Several parts of this design need to know who a space's members are. They need
to know it for the room's own space, which decides who is in a conversation, and
for a container, which decides who could see a room placed there. A space
offers two halves of that:

- **Its access list** says who can read and write. A pattern reads its own
  principal's level (`spaceAccess()`), and, for a principal the list
  admits, the principals it names, with the `*` entry apart
  (`spaceMembers()`). The space's own tools change it.
- **Its participants**, the profiles its root lists (`participants`, which a
  pattern in the space reads through `wish({ query: "#default" })`), name
  people, but each entry is a claim: any participant can add any profile, by
  joining the space ([shared-profile rosters](../shared-profile-rosters.md)). A
  room in a space of its own is that root, and keeps them itself. The Loom
  root and such a room offer them the same way, as a link to the roster each
  stores (`participantsLink()`, in
  `patterns/system/social-space/participants.ts`), so a reader reads what is
  stored without deriving the root.

A **member set**, each principal the access list names with the participants
whose profile is that principal's own (`profileOwnerOf()`), and with none for a
named principal who has no entry, combines the two. The `*` entry adds no one
to it. It is a property of the space, the same for every pattern in it.
`memberSet()` in the shared social-space code
(`patterns/system/social-space/member-set.ts`) joins it from the access list and
the roster with `joinSpaceMembers()`, the join a host applies too, through
`spaceMembersAt()` ([space access](../../features/space-access.md#pairing-members-with-their-profiles)),
so a member set reads the same wherever it is computed. A client reads a space's
members from the member set its root offers, as `members`, rather than from any
one room in it. The Loom root and the system default app offer it, and so does a
FabriChat room in a space of its own, which is that root. Until a space offers
one, a reader shows the participants as claims.

With a member set:

- Starting a conversation from a social space's members yields principals
  directly (see [`FabriChatManager.md`](FabriChatManager.md#prerequisites)).
- A client can tell whether a container admits anyone besides a direct room's
  two members, which it must know before placing that room there (see
  [`FabriChatPlacement.md`](FabriChatPlacement.md#viewers-who-arent-members)).

## Known quirks, accepted for now

- **Crossing creations.** Two managers each keep their own index. If two people
  each start a direct room with the other at the same moment, there are two
  rooms. Each manager records the one it saw first. A tie-break rule is future
  work.
- **Group rooms shown in wider containers.** A container's members who aren't in
  the room see a placement whose room they can't read. That's safe, but it can
  be surprising. A direct room is never placed that way (see
  [`FabriChatPlacement.md`](FabriChatPlacement.md#viewers-who-arent-members)).

## Prerequisites

The design depends on runtime capabilities that don't exist yet. Each document
names the ones it needs, and they are gathered here:

- **A member set for a social space**, readable by the space's members and by
  patterns running there (see [Social spaces](#social-spaces)).
  `spaceMembers()` gives its principals, and `memberSet()` pairs each with
  its profiles; the Loom root, the system default app, and a FabriChat room
  that is its space's root offer the result as `members`.
- **Creating a private space from a pattern.** `Factory.inSpace()` creates a
  space with a random DID whose genesis document grants only its creator
  (`{ [creator]: "OWNER" }`), or the grants `inSpace(name, { grants })` names
  as well ([random space identities](../random-space-identities.md)).
- **Delivering a notice.** A room is offered to its recipient through the share
  inbox their profile points at when the request that creates it names their
  profile, as a group picked from the manager's people does. A member whose
  profile the request doesn't name, or whose profile points at no inbox, is
  reached by nothing but a notice, and nothing delivers a notice to a principal
  who shares no space with the sender end to end (see
  [`FabriChatManager.md`](FabriChatManager.md#first-contact)).
- **Native reviewed acts as trusted gestures.** A client that draws natively
  issues a reviewed act through the sanctioned path
  ([host embedding](../../features/host-embedding.md#10-native-reviewed-controls),
  §10), and a native reviewed act counts wherever a trusted gesture does
  ([§11](../../features/host-embedding.md#11-policy-record-native-reviewed-acts-count-as-trusted-gestures)),
  adding a member included (see
  [`clients.md`](clients.md#the-sanctioned-issuing-path)).

## Implementation status

The four patterns are in `patterns/system/fabrichat/`: `room.tsx`,
`manager.tsx`, `placement.tsx`, and `adapter.tsx`, with the contracts' records
in `schemas.tsx`. The room's stored records and the handlers that write them are
in `room-records.tsx`, and one message's rendering in `message-row.tsx`. The
home pattern holds a manager, and `#chatManager` resolves to it (see
[`HOME_SPACE`](../../common/conventions/HOME_SPACE.md#chat-manager)). Home's
**Chats** tab renders the manager: the user's rooms, each a link that opens the
room as a page of its own, the controls that start a direct or a group chat,
and, when the session's latest start was refused, the reason. A group's members
can be typed as chat addresses or picked from the people the user's rooms list,
each shown by their profile. A refusal of text that isn't a principal also shows
the text. Where the runtime lacks a prerequisite, the patterns depart from this
design, as below.

### Access and principals

- **Membership is set at creation, then the space's.** The manager creates a
  space for a conversation with `FabriChatRoom.inSpace()`, with the room as its
  root and the space declaring itself a `fabrichat-room`, naming grants: the
  creator and each other member OWNER, and everyone WRITE for a group made
  joinable by its link. After that, who is in it changes through the space's
  own tools, and, for a group room, through the room's add control, from which
  any OWNER admits someone as OWNER with `grantSpaceAccess()`. A direct room
  keeps its two members, so its room offers no add. A client that draws natively can
  offer it too, through the sanctioned issuing path (see
  [`clients.md`](clients.md#the-sanctioned-issuing-path)).
- **A room keeps its own participants.** A room in a space of its own keeps
  the space's participants through `addParticipant`, the roster's one writer
  (`patterns/system/loom/participants.tsx`): the manager that creates the
  room adds its user, and each member it offers the room to by a profile,
  from an event that follows. Accepting or joining a room adds no one. A
  member offered the room by no profile, or one the roster misses otherwise,
  is not on the roster until they open the room in the labs shell, which lists
  their profile where the roster lists none of theirs
  ([`private-inbox.md`](../../features/private-inbox.md#joining-a-space-the-user-visits)),
  or another host sends the room's `joinAsViewer`
  (`patterns/system/social-space/join-as-viewer.ts`), which lists the sender's
  own profile, as every social space's root does. A room in an existing
  social space keeps none: it lists that space's participants, and joining it
  joins the space, through the root's own `addParticipant`.
- **Principals.** A handler learns the principal it acts for
  (`currentPrincipal()`), so the manager refuses a direct room with the user
  themself and leaves them out of a group's other members. The manager takes
  principals as typed. A room offers a direct chat with each of its members
  who has a profile, except the viewer, by naming that profile to the
  `openDirect` of the viewer's manager, found with `#chatManager`, which reads
  whose it is (`profileOwnerOf()`). `accept` takes a direct room's
  counterpart from the label on its `about.record`, and refuses one the event
  names otherwise (see [writers and labels](#writers-and-labels)).
- **A direct room is labeled by its counterpart's principal.** The manager's
  rendering labels a direct room with no title `With` and its counterpart's
  principal, shortened by `shortDid()`, rather than by the counterpart's
  profile name, as [`ChatRoomAbout`](ChatRoomAbout.md) says a client shows it.
  The room's entry names the counterpart by principal, and, when the manager
  knew one, by a handle on their profile (`counterpartProfile`, see
  [`ChatIndexEntry`](ChatIndexEntry.md)), which a client can compare with the
  profiles it holds without reading anything. The profile's name is in the
  profile's space, so a label read from it would open one profile's space for
  each direct room whenever the rooms are listed.
- **Creation takes one transaction.** The space comes with its grants, so
  writing the room, the manager's notices, and its index entry happens in one
  commit, rather than in the design's resumable steps, and a request's outcome
  is `done` or `refused` from the start. A request already decided changes
  nothing when it arrives again.
- **No container creates placements.** A client does. A placement reads its
  viewer's access to the room's space, so `"none"` shows as `"not-member"`,
  and a level not known yet as `"unavailable"`, except that a room whose
  `spaceDeleted(room)` returns `true` shows as `"deleted"` whatever its level.
### Writers and labels

- **Every record names its writers.** Beyond what the design requires of
  messages and reactions, the title a member set has a write policy naming
  the handler that writes it, so no other code can write it, even code a member runs in the
  room's space. A message's policy names the send handlers, `commitEdit`,
  `commitDelete`, and `commitObliterate`, and a reaction's the two reaction
  handlers, which is what admits each one's push onto its list and its removal
  from it; the lists themselves carry no policy.
- **A start is checked where it creates a room.** `openDirect` and `createGroup`
  are performed by a handler of their own, `commitStart`, and the record a
  manager-created room keeps about itself names that handler and `ChatStart` on
  `ChatStartSurface` as its only writer, so a start that creates a room commits
  only from that reviewed gesture; without it, its run is refused whole, and
  records no outcome. A start that creates none, `openDirect` finding a direct
  room already shared or a start that is refused, commits without one, and
  grants no one access. Such a start may still offer the room it finds to its
  counterpart, since the start that created it and granted them access was the
  gesture, as the add that admitted a member is for `offerRoom`. The manager's other acts are performed by
  `commitManager`, with no gesture. A participant's chip in a room sends its
  click to the viewer's manager's `openDirect` itself, since a reviewed gesture
  does not carry across a `send` from another handler. It names the participant
  by their profile, bound as its control's `name`, which crosses into the
  click's event as the profile's cell; the manager reads the counterpart as
  the principal whose own profile it is (`profileOwnerOf()`), and offers the
  room through the
  share inbox the profile points at. A chip a room rendered before its control
  named a profile names the participant's principal instead, as
  `target.dataset.counterpart`, which the manager still reads.
- **Labels under a gesture.** Messages and reactions are labeled
  `authored-by` under a reviewed gesture, as the design says, and so is
  `about.record`, under the start that created the room. `about` is the room's
  own view, with its `policy`, a document the room writes when it starts, and
  `about.record` links the stored record.

### Records

- **Pushed records.** Each message and each reaction is an object pushed onto
  a list, a document of its own, so writing one never rewrites another, and a
  record keeps the label its own writer gave it. Nothing is addressed by a
  key: a record is identified by its cell, and a handler is handed the one it
  acts on.
- **Reactions are a list the message links.** Each message links a list of its
  own reactions, a document the send makes empty and only the reaction
  handlers write after that, until a deletion or an obliteration drops the
  link.
- **Once per event.** A handler runs once per event, which the runtime
  guarantees, so the room keeps no memory of the events it has acted on, and
  a rendered control sends no `requestId`.
- **Thread summaries.** `messages.threads` is derived in the pass that places
  each message in the views, which groups the messages by the thread each one
  names, once for the whole room. So the summaries together, with each one's
  newest messages and title, cost one pass over the messages rather than one
  per message, and no stored counter can drift from the threads it counts. A
  change to the messages derives them again, as it does `latest`.
- **Notices and offers.** A manager's notice id is `[recipient, requestId]` as
  JSON, and an offer's `id` is the `requestId` alone. An offer reaches the
  recipient's inbox, and their host's share intake vets it and registers the
  room's space in their Home's shared-space catalog
  ([`private-inbox.md`](../../features/private-inbox.md#the-share-intake)),
  where their manager lists it, and then sends the room to their manager's
  `accept`, with `keepArchived`, which records a direct room in their `direct`.
  The sender adds to the room's participants each member it offers the room to,
  and queues a notice only for a member offered nothing. An `openDirect` that
  names `profile` and finds a direct room with a notice for its counterpart
  still waiting offers them the room then, unless its roster lists them, in
  which case it drops the notice. Any other notice whose
  recipient has joined, the one an offer adds them for included, is dropped
  when its sender's manager next joins the room, which reads the room's roster
  only when it holds a notice of the room. A room is offered only
  to someone the request names by profile, when the profile points at an inbox:
  an `openDirect` naming `profile`, a participant's chip, whose click names
  the participant's profile, or a `createGroup` naming `profiles`, as the
  manager's group control does for each person picked from its `people`. The
  manager's direct start control, and the chat addresses typed into its group
  control, name members by principal.
  Nothing delivers a notice yet (see
  [first contact](FabriChatManager.md#first-contact)), so the manager's
  rendering shows each queued notice with a link to its room, for the room's
  creator to send on, until it is reported delivered or the room's roster
  lists its recipient. Whoever opens the room's link in the labs shell joins
  it by the visit, which has Home register and the manager accept a room Home
  holds no entry for
  ([visiting rooms](../../features/private-inbox.md#joining-a-space-the-user-visits)).
  Whoever opens it in another host, or forgot the room, joins it by writing in
  it: the room sends the writer's manager `joinRoom`, which lists the room, or
  lists a forgotten one again.
- **The index discovers rooms and keeps individual choices.** The manager
  lists saved standalone rooms from Home's shared-space catalog, and finds
  declared conversations through other saved spaces' root `chatRoom` links.
  Explicit per-room membership records keep joins and forgotten conversations
  independently of their containers. Resolved room identity deduplicates every
  discovery path. A room added to a saved container appears reactively;
  forgetting it leaves the container saved. Accepting or joining a declared
  room supplies its container's declaration, and restores an archived room
  unless an acceptance sets `keepArchived`. A successful message or reaction
  sends this declaration to `joinRoom`. The host can also join the declared
  conversation when the user visits a container, having Home register a Loom
  it holds no entry for first
  ([visiting rooms](../../features/private-inbox.md#joining-a-space-the-user-visits)).
- **Request ids.** A rendered control sends no `requestId`, and the manager
  uses the event's own key (`eventKey()`), which is the same on every run of
  that event.

## Identity and presentation

The five questions from [multi-user
patterns](../../common/patterns/multi-user-patterns.md#what-a-spec-should-capture-about-identity):

1. **The current viewer** is resolved with `wish({ query: "#profile" })`, never
   typed in.
2. **Each person is displayed** with `cf-profile-badge`, bound to the profile
   link on their messages and in their space's participants, and read when
   drawn. FabriChat stores no names or avatars, so a changed name shows
   everywhere, history included. A profile that can't be read shows as a neutral
   placeholder (see [`ChatProfile.md`](ChatProfile.md)).
3. **Shared and per-user state.** A room's history is `PerSpace` in the room's
   space, and its members are that space's. The manager's index is in
   the user's home space. Drafts are `PerUser`, kept by the room's own
   `[UI]`, since they belong to one person and not to the room.
4. **A person is identified** by cell reference with `equals()` for display, and
   by principal for direct-room lookup. Never by display name.
5. **Authorship is attested.** Every message and reaction carries an
   `authored-by` label for its writer. A message counts as verified when that
   principal is the one its linked profile represents, which is the check
   `cf-cfc-authorship` makes.

## Non-goals

- Bridges to outside messaging networks.
- Typing indicators, presence, and read receipts.
- Notifications and push delivery.
- Encryption beyond what a space's access list provides.
