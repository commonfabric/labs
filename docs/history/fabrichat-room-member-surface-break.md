---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Record of the deliberate contract break taken when a FabriChat room stopped offering an add of its own, removing `addMember` and `addRequests` from its result, which the pattern-update gate reads as result fields removed against the room's recorded baselines."
---

# FabriChat: a room's own add, retired

A FabriChat room (`patterns/system/fabrichat/room.tsx`) offered an add of its
own. Its `addMember` stream granted a person OWNER on the room's space from a
trusted gesture on `ChatAddMemberSurface`, then asked the viewer's manager to
offer them the room through its `offerRoom`. Its `addRequests` held each of
the reader's adds' outcomes, merged with the manager's verdict on how the
person was told. Its rendering held the add control, with a picker of the
people the viewer's manager listed (`askedPeople`), which `askForPeople`
asked for.

Now a room's space is offered to someone through the space itself: by the
host-side functions in `runtime/piece/src/ops/social-space-membership.ts`,
which the labs shell's people panel and a service's share verbs drive, and by
invitation links. The room offers no add, so `addMember`, `addRequests`, the
add control and its picker are gone, and the room no longer calls
`grantSpaceAccess()`. `canAdd` stays, reworded: it says whether the reader may
offer the room's space to someone, an OWNER of a group room in a space of its
own, which a native client reads to decide whether to offer that act.

What a room created with members still relies on stays as it was: the
manager's `createGroup` with `members` and `profiles`, `openDirect`, and the
grants, offers and notices `createRoom` makes for them (`offerRooms`,
`deliverOffers`, `joinRooms`, `outgoingNotices`, and the `people` the group
control picks from). They go once a native client creates a group and then
offers it, which the change that removes them records. Until then the
manager's result and stream schemas are unchanged, so Home's contract does not
change either:

- `offerRoom` stays declared with its event type, and refuses every request
  ("A room is offered through its space's people."). `offerMember`, which
  found a profile for a member named by principal alone, is gone.
- `createGroup` refuses `joinableByLink: true` ("A group can't admit everyone
  who has its link. Invite people with an invitation link instead."), and the
  manager's group form no longer offers it. The field stays declared.
- A request outcome's `delivery` stays declared; no act records it.

Each kept piece carries a `TODO(manager-member-surface)` naming the condition
for its removal: `offerRoom` and its act, the event's `member`, `members` and
`joinableByLink`, the outcome's `delivery`, `people`, the group form's draft,
and `createRoom`'s grants, offers and notices for a group's other members
and for a direct room's counterpart named by principal alone.

## What the gate reports

Against 198 of the room's 204 recorded baselines (`system/fabrichat/room.tsx`),
the pattern-update proof reports `existing result field was removed` at
`result.addMember` and `result.$VIEWS.room.addMember`, and, against 189 of
them, at `result.addRequests` and `result.$VIEWS.room.addRequests`. The other
six baselines predate the room's add. No other pattern's contract reports
anything: the manager's and Home's are only not recorded, since each embeds the
room's module identity, and are recorded with this change. Measured before the
change was built, with only the room's two outputs removed, Home's check over
its recorded baselines forgave exactly what it forgave on `main` (936 issues
over 120 pairs) and reported nothing else.

Ten entries already named 197 of those baselines, for earlier breaks. Each
names these four paths beside its own, and cites this record for them in its
reason. The one baseline no entry named, `20261211T001353Z-ewcY06cQgsr6ZRCp`,
is named by an entry of this record's.

## What a running piece sees

- No stored argument changes. A room's per-user record of its reader's adds,
  which the room kept outside its argument, is left behind, unread: an updated
  room offers no `addRequests`, and `fabrichat-update-rehearsal` reads it
  absent after the update where the deployed release read the add it seeded.
- An updated room shows no add control and no picker of people, and its
  `[VIEWS].room` names no `addMember`. Its members, participants, messages,
  retitles and `canAdd` are as they were. Whoever an earlier add admitted is
  still a member, since the space's access list is unchanged.
- An owner's manager keeps the outcomes and notices earlier adds left: a
  request outcome's `delivery` reads as it did while the manager keeps it, and
  a notice an add queued for someone named by principal alone is listed until
  it is delivered or they join the room.
- A room whose space grants `"*"`, as a group made joinable by its link did,
  keeps that grant: nothing changes an existing space's access list.
- A native client outside this repository no longer sends `addMember` or reads
  `addRequests` (its own session confirmed this on 2026-12-11), and reads
  `canAdd`, which stays.

## The decision

@danfuzz, 2026-12-11, ruling Q16-A: retire the room's member surface now,
except what `createGroup` with `members` relies on, which waits until a native
client creates a group and then offers it. The break is declared under his
2026-10-22 ruling that FabriChat drops old-pattern rooms rather than migrating
them; no migration is built. The entries forgive only these paths, and only
against the baselines named. The contracts recorded with this change are gated
as usual from then on.
