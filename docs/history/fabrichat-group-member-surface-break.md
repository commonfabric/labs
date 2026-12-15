---
status: historical
created: 2026-12-12
archived: 2026-12-12
reason: "Record of the deliberate contract break taken when FabriChat's manager stopped creating a group with members of its own, removing `offerRoom`, `people`, `askedPeople`, `askForPeople` and the stream events' `member` and `joinableByLink`, which the pattern-update gate reads as result fields removed against the manager's and Home's recorded baselines."
---

# FabriChat: a group's own members, retired

FabriChat's manager (`patterns/system/fabrichat/manager.tsx`) created a group
with members of its own. `createGroup` took the other members' principals in
`members` and their profiles in `profiles`; `createRoom` granted each of them
OWNER on the new room's space, added each member named by profile to its
roster and offered them the room through each share inbox their profiles
pointed at (a member whose profiles pointed at none was sent nothing and got no
notice), and queued a notice for each member named by principal alone. The
manager's group form held a field of chat addresses and a picker of the people
the user's rooms list (`people`, `askedPeople`, which `askForPeople` asked
for). `offerRoom`, which refused every request since the room's own add went
(`fabrichat-room-member-surface-break.md`), and `createGroup`'s
`joinableByLink`, which the manager refused, stayed declared until this change.

Now a group is created with its creator alone, who offers its space to people
once it exists, through the space itself: the host-side functions in
`runtime/piece/src/ops/social-space-membership.ts`, which the labs shell's
people panel and a service's share verbs drive, or an invitation link.

- `createGroup` refuses a request whose `members` or `profiles` names anyone,
  with the reason "This app can't start a group this way. Update the app, then
  create the group and add people to it.", checked before anything else the
  request holds. `members: []`, and a request with no `members` at all, create
  the group. `members` and `profiles` stay declared on the event so that a
  request naming people is read and refused, rather than creating a group they
  are not in; the pattern compiler refuses a handler's read of a field its
  event type does not declare.
- `createRoom` grants, offers and queues a notice for a direct room's
  counterpart only. A direct room is unchanged: `openDirect` still grants its
  counterpart, offers the room through the profile it names, or else queues a
  notice, and re-offers a found room whose notice still waits.
- `offerRoom` and its act, the event's `member` and `joinableByLink`, the group
  form's member field and picker, `people`, `askedPeople`, `askForPeople`, and
  a request outcome's `delivery` are gone.

## What the gate reports

Against all 49 of the manager's recorded baselines
(`system/fabrichat/manager.tsx`), the pattern-update proof reports `existing
result field was removed` at up to 32 paths: `result.offerRoom`,
`result.people`, `result.askedPeople` and `result.askForPeople`, each also
under `result.$VIEWS.chats`, and `member` and `joinableByLink` under each of
the six streams that share the manager's event type (`openDirect`,
`createGroup`, `accept`, `joinRoom`, `forget`, `delivered`), again also under
`result.$VIEWS.chats`. Older baselines, which predate `people` or
`joinableByLink`, report fewer of them. Home (`system/home/home.tsx`) types
its `chatManager` as the manager's output, so against 104 of its 130 recorded
baselines it reports the same paths under `result.chatManager`. No other
pattern reports anything but a contract not recorded.

Ten manager entries and nine Home entries already named 38 and 92 of those
baselines, for earlier breaks. Each now names the paths its own baselines
blame beside its own, and cites this record for them in its reason. The
baselines no entry named, 11 of the manager's and 12 of Home's, are named by
two entries of this record's. The Home entry carries Dan's ruling (Q22-A,
2026-12-12) as its `requiredPatternOverride`, since Home is a required
pattern; the existing Home entries keep the rulings they were granted under.

## What a running piece sees

- No stored argument changes. A manager rolled forward lists its rooms,
  requests, direct rooms and notices as it did. A stored outcome's `delivery`
  is no longer declared, and nothing reads it.
- A manager's rendering offers a group's title alone, with no member field and
  no picker of people.
- A group created before the update keeps every member it admitted: nothing
  changes an existing space's access list, and a notice it queued for someone
  named by principal alone is listed until it is delivered or they join.
- A client that names members in `createGroup` is refused, with the reason
  above, and creates no group. A native client outside this repository sends
  `createGroup` with `members: []` and no `profiles`, reads `startOutcomes`,
  and offers each person the space itself (its session confirmed this on
  2026-12-13); installed copies older than that see the refusal until they are
  updated. Its `main` sends neither `offerRoom` nor `joinableByLink`.

## The decision

@danfuzz ruled on 2026-12-12 (Q21-A) that a `createGroup` naming people in a
non-empty `members`, or any `profiles`, is refused with a reason telling the
person to update their app, and that `members: []` keeps working. He ruled the
same day (Q22-A) to do this now, which is his named ruling for Home's
`requiredPatternOverride`: "Dan, Q22-A, 2026-12-12: retire FabriChat's group
member surface". The break is declared under his 2026-10-22 ruling that
FabriChat drops old-pattern rooms rather than migrating them; no migration is
built. The entries forgive only these paths, and only against the baselines
named. The contracts recorded with this change are gated as usual from then
on.
