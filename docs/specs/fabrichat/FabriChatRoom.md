# FabriChatRoom

`FabriChatRoom` is an implementation of [`ChatRoomOutput`](ChatRoomOutput.md),
which states everything a room does: where it lives, its membership, its facts,
and its streams. This document says how this implementation does it.

Its records and surfaces are named for the contract rather than for the
implementation, because they are part of the contract: `ChatMessage`,
`ChatReaction`, and the surfaces the table under [writers](#writers) names.

## State

The room keeps these `PerSpace` values, shared by everyone the space admits:

- The contract's own records: `about` and its messages. The messages are a
  list in the order the room recorded them, each message an object pushed onto
  it and so a document of its own. Each message links a list of its own
  reactions, a document the send that made the message makes, which each
  reaction is pushed onto, and links each file it attaches, an entry of its
  space's store, which the send reads to check it and the room never writes.
- Those who joined the room: profile links, in the order they were added, a
  roster only `addParticipant` writes
  (`patterns/system/loom/participants.tsx`).
- The title a member last set: one keyed record, absent until a member sets
  one, which only `commitSetTitle` writes. `about.title` is computed from it
  and, where it is absent, from the title `about.record` holds.
- What the room keeps about its threads, `threadInfo`: one keyed record per
  thread, keyed by its root, absent until a member titles the thread, holding
  the root's own cell and the thread's `title`. A send that starts a thread with
  a `threadTitle` writes one, and so does `commitSetThreadTitle`. A thread's
  summary takes its `title` from it and, where it is absent, from its root's
  text (see [`ChatThreadSummary`](ChatThreadSummary.md#titles)).
- Where the room keeps its space's file store, for a room that is its space's
  root: a `FileStoreRecord`, `{}` until `ensureFileStore` creates the store
  (see [`FileStore`](../fabrifile/FileStore.md#where-it-lives)), which it
  offers as `fileStoreRecord`. A room that isn't its space's root keeps none,
  and reads the record its container offers as `fileStoreRecord` instead.
  `ensureFileStore` sends the store's own handler only where the container
  offers one, since its binding to the container's field reads as one whether
  or not it is there.

`participants` is a link to the roster the space's root stores
(`participantsLink()`, in `patterns/system/social-space/participants.ts`); the
messages' authors are not among them. A room with `about`, which only a manager
creates, is its space's root, and offers its own roster: its `#default` is
itself. A room without `about` keeps no roster: it offers the participants its
container, the space's root as `wish({ query: "#default" })` finds it, offers,
and its `addParticipant` sends that root's own, so joining it joins the space.
The roster such a room stored before is neither read nor written.
`messages` (its `count`, `oldestAt`, `newestAt`, `latest`, and `threads`) is
computed from the messages when it's read, and isn't stored.

The room finds its reader's profile with two `#profile` wishes. One is the
user's, which every session of the user shares, and the other is declared
`PerSession`, so each session holds its own. `canSend`, `canAdd`, `viewer`, and
`messageRights` are computed for each session, in a `PerSession` instance of
each, from the profile the session's own wish finds: `canSend` from the
reader's access and profile, `canAdd` from their access, `viewer` from their
profile and access, and `messageRights` from those and the messages, for every
message at once.

The room's rendering and its handlers read the user's profile, and the
rendering reads none of those four values. The user's wish holds one answer
for all of a person's sessions, so a session that acts as a profile the
person's other sessions do not act as shares their answer: where the room is
served, the wish answers once for the user, and where each client runs it, the
answer is the one written last. Where a host gives two sessions of one
person different preferred profile spaces and each client runs the room, the
two sessions write the user's answer back and forth, and a send from one of
them can fail with a `CommitConvergenceError` and be lost. The shell sets no
preferred profile space, so it does not produce this.

What the rendering derives of its reader is stored for each user, in `PerUser`
values: whether its composers are disabled,
whether its retitle and add controls show, and one small record of the reader,
their principal, whether they can send, and whether they hold OWNER. Each
message row decides its own edit, delete, and obliterate controls from that
record and its message, in one `PerUser` value of the row, beside one value it
derives from the message alone, which every reader shares. For each emoji its
message holds reactions with, the row derives one more `PerUser` value, which
says whether the reader is among the emoji's reactors. A page load is a new
session, so a value stored for each session is derived again by every load, and
a runtime that serves the room derives it for every load. Stored for each user,
it is derived once for that user, and a later load of theirs derives none of it
again.

`members` is computed by `memberSet()`, in the shared social-space code
(`patterns/system/social-space/member-set.ts`), from the space's access list,
which `spaceMembers()` reads, and from the profiles `participants` lists.
Only a member can read the list, and a profile lives in its
owner's own space, so a reader that space refuses reads no owner from it. So
`members` is derived per user: each user reads an instance of their own,
derived under their own access, which every session of theirs shares.

The room's rendering shows its members in a row of chips, one for each member
the reader's `members` lists, mapped from a `PerUser` list of them, so each
reader's chips are their own. A chip shows the member's first profile, or, for
a member with none, their principal, shortened by `shortDid()`
(`patterns/system/social-space/short-did.ts`), and offers a direct chat with a
member other than the reader who has a profile. A participant or an author the
access list doesn't name has no chip. Drawing the row reads the access list
and the profiles the room lists, which `members` reads already, and nothing of
the messages.

The contract's derived `PerUser` value is `members`.

The room's `[UI]` keeps what its reader has open, the drafts, the reply and
the attachments being composed, the open thread, and each row's open editor
and reaction picker, in `PerUser` values of its own. So they follow a person
across their sessions and tabs: a draft typed in one tab is the draft in
another, and a thread open in one is open in the next page load. The main
composer's draft is a cell no derivation reads, so typing changes nothing the
room derives. A reader has one editor open at a time: opening the editor of
one message closes the one open on another.

The add control's picker of people is a pattern of its own, which the room
instantiates only while its reader has it open. The **Add people from your
chats** control opens it for the user and asks their manager for its people
for the session, and **Done adding from your chats** closes it. The manager
lists its people for each session that asks, so what the picker derives is the
session's own: a reader who leaves it open has the room derive it again on
every load until they close it, and a reader who hasn't opened it holds none.
The control that opens the picker shows to every reader who can add, whether
or not they have a manager, since it reads nothing of the manager. An open
picker with no one to offer and no manager to ask says that there is no one
from the reader's chats to add.

The main composer and each thread hold independent drafts, each with the exact
text and the identity of its latest edit. Each thread composer owns a draft cell,
under the mapped occurrence identity of its root's cell. Only the selected
thread's composer is rendered; returning to a thread, including after closing
its panel, restores its draft. A thread submit captured before the selected
thread changed is refused, so its text cannot be sent to another thread. A
refused send keeps its draft. An accepted send clears only the submitted edit,
in the transaction that appends
the message; a newer edit survives even when it has the same text. The submit
gesture carries the text to store, so a pending draft update cannot change a
message's body. Whitespace-only text is checked separately from the text kept
in the message.

The main composer attaches files. Its attach control sends the room's
`ensureFileStore` as it opens its file picker, so that the space has a store by
the time a file is picked. Each file it stores in the blob store it adds to the
space's store with `add`, under its own name or a free one
([FabriFile's clients](../fabrifile/clients.md#adding-a-file)), and keeps in the
composer as that request, which the composer shows as being attached, attached,
or refused with the store's reason. The composer's send attaches the entries
the store added, in the order the files were picked, leaves out any the store
refused, and waits, refusing the send, while a file is still being added; it
reads each request's outcome by its id alone. A send ends the composer's
attachments, and the entries it attaches stay in the store; a refused send
keeps both. Picking more files than the room's `maxAttachments`, or picking
any in a space that still has no store, is refused. The thread composer
attaches nothing.

A file can be taken out before the send, and the composer then removes the
entry its request added, as
[FabriFile's clients](../fabrifile/clients.md#attaching-a-file) require: with
the store's `remove`, under the request id `<add's request id>-remove`, and
only for an entry the outcome of its own `add` names. A file the store has
added is removed as it is taken out. A file still being added leaves the list
and the send at once, and is kept in the composer's state for the user until
the store answers: nothing in a pattern runs when an outcome lands, so the
composer sends its `remove` at the first run of one of its own handlers, an
attach, a take-out or a send, that finds the `add` done, and drops it once the
`add` is refused. A `remove` refused as `not-found` counts as done. Any other
refusal the composer shows once, as the file's name and the store's reason,
until the person dismisses it, and never sends that `remove` again, so the
entry stays. Attaching the same file again is a new `add`. The composer
removes nothing when its room leaves the client, as when the person forgets
it, since nothing it can observe marks that: a file in a draft left that way,
and one taken out while being added with no later run of the composer's
handlers for that user, keeps its entry. That is acceptable, because the
store is meant to be reachable and managed directly, through its own view
([`FileStoreView`](../fabrifile/FileStoreView.md)), where such an entry can be
removed like any other; the composer's removal keeps the common case tidy, and
an entry it leaves is not lost.

A room that is its space's root shows its space's files itself, as a root
offering file storage does ([`FileStoreView`](../fabrifile/FileStoreView.md)).
Beside the attach control, such a room offers a **Files** control once it names
a store (`fileStore`). A room that names none offers none, and so does a room
that isn't its space's root, whose files are its root's to show. Pressing it
opens the files for that user alone, which it keeps in a `PerUser` value of
its own, and the room then instantiates `FileStoreView` on the store, under
the composer. Pressing it again, as **Hide files**, closes them. The view is
mapped from a list of the user's own that holds the store only while their
files are open, so a reader who hasn't opened them holds no view, and nothing
reads the store's entries for them. What the view offers each viewer is the view's own decision.

## Writers

Every write goes through one handler per stream:

| Handler | Stream | Reviewed surface |
| --- | --- | --- |
| `commitSend` | `sendMessage` | `ChatSendSurface` |
| `commitComposerSend` | `composerSend` | `ChatSendSurface` |
| `commitThreadSend` | `threadComposerSend` | `ChatSendSurface` |
| `commitReply` | a message row's `replyInThread`, `replyInBoth`, `replyInMain` | `ChatSendSurface` |
| `commitEdit` | `editMessage` | `ChatEditSurface` |
| `commitDelete` | `deleteMessage` | `ChatDeleteSurface` |
| `commitObliterate` | `obliterateMessage` | `ChatObliterateSurface` |
| `commitSendReaction` | `sendReaction` | `ChatReactSurface` |
| `commitDeleteReaction` | `deleteReaction` | `ChatReactSurface` |
| `commitSetTitle` | `setTitle` | `ChatRetitleSurface` |
| `commitSetThreadTitle` | `setThreadTitle` | `ChatRetitleSurface` |

The four send handlers take a send's reply from different sources:
`commitSend` takes it from the event, `commitComposerSend` from the reply the
composer is composing, which a sent message ends, `commitThreadSend` from the
open thread and the message of it the thread composer quotes, which a sent
message ends, and `commitReply` from the message its control is bound to, which
it quotes, in that message's thread, or the one it roots. They admit and record
a send alike, and are called the send handlers below. Each checks a send's
reply before it writes: that its links fit where it is shown, that its
`thread` is one of the room's messages in no thread, and that its `quotes` is
one of the room's messages, in that thread where it names one (see
[`ChatReply`](ChatReply.md#threads)), which reads at most those two messages. Each
handler is bound to the cells it reads or writes and no others, and reads at
most the message it acts on: nothing it does grows with the room.

The room's own composer and message-row handlers also check the message they
quote at send time: it must not be deleted or obliterated, and a main reply
must quote a message shown in the main conversation. A target deleted after
composition started therefore refuses the send. A plain post in a thread
quotes nothing and remains possible when the root is deleted. `commitSend`
leaves these client responsibilities to its caller, as specified by
[`sendMessage`](ChatRoomOutput.md#sendmessagebody-string-replyto-chatreply-threadtitle-string-attachments-cellfileentry).

Those who joined the room are the exception. The room's `addParticipant`
stream is bound to the roster's one writer, also named `addParticipant`, which
adds a profile with no gesture and no `requestId`: it is a set-add, so a
profile already listed is not added again. The roster's write contract admits
no other writer.

The send handlers and `commitSendReaction` push a value typed
`AuthoredByCurrentUser<TrustedActionWrite<…>>`, so the runtime labels it with
its writer and refuses it without a trusted gesture from the named surface. The
room's own composer sends the text the person submitted, which its handler
reads as `target.value`.

A successful message, reaction or retitle sends `joinRoom`, marked
`ifListed`, to the viewer's manager when one is available and the room is
either standalone or its space's root explicitly declares it through
`chatRoom`. A declared container room includes that root as `container`; a
standalone room needs no container, including when another space declares it.
The manager's separate event checks private Home membership, and brings a
conversation the viewer's chats list up to date; it lists no other, and
restores no forgotten one. Such a join changes no membership and records
nothing. A join
from a message or a reaction, marked `messageAct`, leaves the title the
manager's catalog lists the room under as it is, and any other join brings that
title up to the room's. A message's join carries the message count and the
message's `sentAt` as its `activity`, which the manager keeps as where the
conversation stands (see
[`joinRoom`](ChatManagerOutput.md#joinroomrequestid-string-room-cellchatroomoutput)).
Room write handlers send their
local `joined` stream after recording the write. Its `tellManagerJoined`
handler reads the manager binding and sends `joinRoom` in a separate event,
so the transaction that stores shared messages and reactions reads neither
the manager nor its private catalog.

Every handler in the table runs once per event, and keeps no memory of the
events it has acted on: the runtime delivers one durable stream entry to its
handler exactly once as a completed run, and a client's re-sent append is
deduplicated at its event id
([events](../server-side-execution/events.md), "One entry, one COMPLETED
delivery" and §4). So two sends of the same text are two messages.

An act on a message, and a reply, takes the message by its cell and reads it
alone. A handler checks what the element's write policy does not — whose
message or reaction it is, the obliteration rights, and that a message acted
on or replied to lives in the room's space — and refuses anything else: the
run fails with a reason a person can read, and writes nothing. The room's
rendering offers only acts the viewer can take, so a refusal reaches a client
whose own event broke the rules. An act that would change nothing, such as a
reaction added twice, succeeds and writes nothing. The acts on a message are bound to a
handle on one of the room's records, and the sends to the room's messages,
either of which names the room's space and is read for nothing else for
this. A message's write policy names its handlers, not a room, so the space
is what keeps one room's rules, its kind and its `ownersMayObliterate`, off
a message another room's rules govern, and what keeps a reply from linking
the room to a document of another space.

`commitEdit` and `commitDelete` are admitted only for the message's own sender.
They compare the authenticated event actor with the message's `authored-by`
attestation. A resolved profile is required, but selecting a profile neither
grants nor removes the actor's authorship rights.
`commitEdit` records the new text in place, with the time as `editedAt`.
`commitDelete` records the deletion, which keeps the author and drops the text
and the message's link to its reactions, or, when the room's
`deletionIsObliteration` setting is on, does exactly what `commitObliterate`
does. They have the same kind of write policy as the send handlers.

`commitObliterate` is admitted for an OWNER of the room's space, in a direct
room as in a group room or a space's own chat, when the room's policy states
`ownersMayObliterate`, and for a message's own sender in a direct room. The
handler is bound to that setting as a value, the same value that picks which
policy document `about.policy` links, so a room enforces what it states, and a
binding without the setting lets no OWNER obliterate. One function,
`messageRightsOf()`, states who may edit, delete, and obliterate a message from
its authorship and moderation facts. Handlers identify the author by the
authenticated actor. Displayed `messageRights` and controls use the owner of
the viewer's selected profile, as `profileOwnerOf()` determines from its
attestation and name-chain ownership. Authenticated actor identity is available
only inside handlers, so a selected profile can offer a control the handler
refuses. Obliteration needs no resolved profile.
`commitObliterate` rewrites the message to its tombstone, which drops its author
and its link to its reactions. So the message's write policy admits it alongside
the send handlers, `commitEdit`, and `commitDelete`.

Every time a handler records, a message's `sentAt` and `editedAt` and a
reaction's `sentAt`, is its own handler clock's reading when it made the
record. Nothing is unique about it, and nothing keys by it: a message or a
reaction is identified by its cell.

A reaction is never toggled, since a repeated or delayed toggle can turn into
the opposite of what the person meant. `commitSendReaction` and
`commitDeleteReaction` each change nothing when the reaction is already as
asked.

`commitSendReaction` reads the message's reaction list, and pushes a reaction
onto it unless the sender already has one there with that emoji.
`commitDeleteReaction` reads the list, and removes the sender's reaction with
that emoji by its cell, with `removeByValue()`, the mergeable removal, so a
reaction added and one removed at the same moment both land. It checks the
reaction's `authored-by` attestation against the authenticated actor. Reaction
addition and tallying identify reactors by profile. The reactions
are a separately authorized part of the message: the list is a document of
its own, which the send that made the message made and the message links, so
the send handlers and `commitEdit` can't write a reaction, and the reaction
handlers can write nothing else (see
[`ChatMessage`](ChatMessage.md#who-wrote-what)). A list carries no policy of
its own: each element's policy governs pushing it and removing it, and the
reaction's names the two reaction handlers.

`about.record` is stored as `AuthoredByCurrentUser`, written once by the handler
that creates the room, so it is labeled with its creator, and `about` links it.
`commitSetTitle` stores the title a member sets the same way, as a record of its
own, so it is labeled with that member, and the creator's record keeps its
label. It records each retitle's outcome in the sender's own `titleRequests`,
kept `PerUser`, under the event's `requestId`, and a request already there
changes nothing; a refusal writes nothing else. A thread's title is stored the
same way, labeled with the member who last set it, by `commitSetThreadTitle`,
which records its outcomes in `threadTitleRequests`, and by `commitSend` and
`commitThreadSend` for a send that titles the thread it starts. Its record's
policy names those three. A stored policy keeps every writer it names, whether
or not a later schema lists it, and gains one only where a release admits it.
`canSend` is computed for each session from the reader's access and whether
their profile resolves.

## Configuration

[`ChatRoomOutput`](ChatRoomOutput.md#implementation-defined-behavior) leaves
some behavior to the implementation. `FabriChatRoom` has an affordance for
configuring each of them: a room's settings, kept apart from the room's
record. The configuration itself isn't built at first. The first build fixes
each setting at an initial value:

| Setting | `ChatRoomPolicy` key | Initial value |
| --- | --- | --- |
| OWNERs may obliterate messages, anyone's | `ownersMayObliterate` | yes in a group room or a space's own chat, no in a direct room |
| An edit or a plain deletion keeps the version it replaces | `keepsHistory` | no |
| A sender's deletion obliterates their message | `deletionIsObliteration` | no |
| How far before the clock a proposed time is accepted | `proposedTimeMaxAgeNsec` | 10 minutes |
| How far after the clock a proposed time is accepted | `proposedTimeMaxLeadNsec` | 10 seconds |
| How long an entry stays in `recentActivity` | `recentActivityWindowNsec` | 10 minutes |
| How many of the newest messages `messages.latest`, and a window, hold | `maxWindowCount` | 100 |
| The most message windows a session can have open | `maxOpenWindows` | 50 |
| The most attachments a message may have | `maxAttachments` | 10 |

These are the first build's values. Once the configuration exists, rooms can
differ from them. The room reads `ownersMayObliterate`,
`deletionIsObliteration`, `maxWindowCount`, `maxOpenWindows`, and
`maxAttachments`; the other
keys are stated for
the policy's shape, which a user's Home carries, and read by nothing. `ownersMayObliterate` is there for a group room with many
OWNERs; a direct room is set up without it, and its two people each obliterate
only their own messages. The room's kind picks which policy document
`about.policy` links, one stating `ownersMayObliterate` and one not, unless
`FabriChatRoomCore` is given the setting as an input, which the room's own
pattern leaves unset. Nothing in the room's rendering shows or changes it. A
room states its settings in `about.policy`
([`ChatRoomPolicy`](ChatRoomPolicy.md)), with every key present. Its handlers
are bound to `ownersMayObliterate` as the value that picks that document, so
what the document states is what the room allows.

## Prerequisites

- **A private space, created from a pattern.** The manager's
  `FabriChatRoom.inSpace()` creates a space with a random DID whose genesis
  document names its creator an OWNER, plus the grants it names
  ([random space identities](../random-space-identities.md)), reserves the
  room as the space's root
  ([custom space roots](../../features/custom-space-roots.md)), and declares
  the space's kind ([space kinds](../../features/space-kinds.md)).
- **Once-only delivery.** The room keeps no memory of the events it has acted
  on, so it relies on the runtime delivering each durable stream entry to its
  handler exactly once, and deduplicating a client's re-sent append at its
  event id ([events](../server-side-execution/events.md), §4).
