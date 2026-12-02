---
status: historical
created: 2026-12-01
archived: 2026-12-01
reason: "Record of the deliberate contract break taken when a FabriChat room stopped offering `participantEntries` and `participantPrincipals`, which held the room's `members` in older shapes, and which the pattern-update gate reads as existing result fields that were removed against the room's recorded baselines."
---

# FabriChat: a room offers its members only as `members`

A FabriChat room (`patterns/system/fabrichat/room.tsx`) offered its membership
three ways, each derived per user: `members`, the member set of the room's
space; `participantEntries`, one entry for each of the members' profiles,
paired with the member's principal; and `participantPrincipals`, the members'
principals in the order of `members`. The last two were derived from
`members`, kept only for clients that read them before `members` existed, and
marked deprecated. The room now offers `members` alone, directly and through
`$VIEWS.room`.

This is the last step of the usual staging for that change: offer the new
surface, move every reader to it, then remove the old one.

## What the gate reports

Against 102 of the room's 199 recorded baselines
(`system/fabrichat/room.tsx`), the pattern-update proof reports
`existing result field was removed` at four paths:

- `result.participantEntries`
- `result.participantPrincipals`
- `result.$VIEWS.room.participantEntries`
- `result.$VIEWS.room.participantPrincipals`

The other 97 report nothing at those paths. No other pattern's contract
reports anything: the manager's and Home's results don't carry the room's
result.

Three entries already named 100 of those baselines, for earlier breaks: the
reply split's entry naming four baselines, the per-session reader answers'
entry naming 23, and the stored roster's entry naming 73. Each names the four
paths beside its own, and cites this record for them in its reason. The two
baselines no entry named, `20261122T211025Z-SKc99Uko2TEICZOL` and
`20261122T212043Z-AHnMdkgn_9BON3Xh`, are named by one entry of this record's.

## What a running piece sees

- No stored argument changes, so no stored record fails to read. The two
  outputs were derived, each into a per-user document named by its binding
  (`participantEntriesForUser`, `participantPrincipalsForUser`); those
  documents are left behind, unread.
- A reader of either field finds it absent. Nothing in this repository reads
  them, apart from the frozen copies of earlier FabriChat source that tests
  serve as fixtures.
- A native client outside this repository stopped reading both fields on
  2026-11-23, reading `members` instead and treating a room without `members`
  as one nobody has joined. On 2026-12-01 @danfuzz confirmed that everyone
  running that client is within about a day of its current source.

## The decision

@danfuzz, 2026-11-23: retire the two fields, staged as usual (offer the new,
convert the readers, remove the old), once the native client no longer reads
them. That condition was met on 2026-12-01, as above. The break is declared
under his 2026-10-22 ruling that FabriChat drops old-pattern rooms rather than
migrating them; no migration is built. The entries forgive only these four
paths, and only against the baselines named. The contract recorded with this
change is gated as usual from then on.
