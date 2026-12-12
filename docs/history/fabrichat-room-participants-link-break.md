---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record of the deliberate contract break taken when a FabriChat room's `participants`, and the Loom root's, became an optional link to the roster the space's root stores, replacing the room's `roster`, which the pattern-update gate reads as a result field that is no longer required against the room's and the Loom root's recorded baselines."
---

# FabriChat: a room's participants, linked to its space's roster

A FabriChat room (`patterns/system/fabrichat/room.tsx`) offered two lists of
people. `participants` was computed: the room's own roster, and, for a room
that isn't its space's root, its space's participants as the root offered them
(`wish({ query: "#default" })`) ahead of it. `roster` was a link to the roster
the room stored, so that a handler reading it read the list as stored
(`fabrichat-room-roster-stored-break.md`). The Loom root
(`patterns/system/loom/main.tsx`) offered `participants` computed from its
roster, too.

Now a room's `participants` is a link to the roster its space's root stores,
and `roster` is gone. `participantsLink()`
(`patterns/system/social-space/participants.ts`) builds the link, and the Loom
root offers its `participants` through it as well. A room that isn't its
space's root keeps no roster: its `participants` is its container's, its
`members` are joined from its container's participants, and its
`addParticipant`, which its `joinAsViewer` and a manager's joins send, sends
the container's own `addParticipant`. The roster such a room stored is neither
read nor written. The manager reads each room's `participants` where it read
`roster`, in all six of its readers.

The default app, which updates itself in every space, keeps its computed
`participants`: making it optional would be a break on a pattern every space
runs, which takes a ruling this change does not have. A manager's
`ChatRoomLink`, which types the rooms in the events its streams accept, keeps
`roster` declared beside `participants`, so neither the manager's contract nor
Home's changes.

## What the gate reports

Against all 203 of the room's recorded baselines (`system/fabrichat/room.tsx`),
the pattern-update proof reports `result field is no longer required` at
`result.participants` and `result.$VIEWS.room.participants`. Against 24 of the
Loom root's 25 (`system/loom/main.tsx`), it reports the same at
`result.participants`; the 25th, `20260920T232507Z-_ewvPy8qDJYL47km`, predates
the root offering `participants`. No other pattern's contract reports anything.

Ten entries already named 199 of the room's baselines, and two named two of the
Loom root's, for earlier breaks. Each names these paths beside its own, and
cites this record for them in its reason. The four room baselines and 22 Loom
baselines no entry named are named by one entry of this record's for each
pattern.

## What a running piece sees

- No stored argument changes. A room's roster, and the Loom root's, are the
  documents they were; `participants` now links to them, and the stored copy
  each computed `participants` held is left behind, unread.
- A room that is its space's root lists the people it listed, since its
  `participants` already was its own roster alone. A reader of an empty room's
  `participants` finds it absent where it found `[]`, as a reader of `roster`
  did.
- A room that isn't its space's root, such as a Loom's chat, lists its
  container's participants alone. Someone its own roster listed, and its
  container's doesn't, is no longer among its participants, and their profile no
  longer counts toward them in its `members`: while the space's access list
  names them, they are still a member, shown by their principal
  (`shortDid()`), with no profile. Measured by
  `patterns/system/fabrichat/container-participants.test.tsx`, whose room's own
  roster lists a profile of the viewer's that the Loom's doesn't: the viewer is
  the one member, with no profile, until they join. A join through the room
  then lands on the Loom's roster, and the room's own is left as it was.
- Nothing outside this repository reads a room's `roster` or `participants`: a
  native client reads `members`. A service outside this repository reads a
  Loom root's stored export only to see that it names `participants`, which it
  still does, and reads the list itself from the root's argument, which is
  unchanged.

## The decision

@danfuzz, 2026-12-10, ruling Q9-A on the plan for a social space's join: a Loom
chat room's participants are the Loom's alone, and the room's own roster is no
longer written or read. The break is declared under his 2026-10-22 ruling that
FabriChat drops old-pattern rooms rather than migrating them; no migration is
built. The entries forgive only these paths, and only against the baselines
named. The contracts recorded with this change are gated as usual from then
on.
