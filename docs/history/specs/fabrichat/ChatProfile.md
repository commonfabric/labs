---
status: historical
created: 2026-09-28
archived: 2026-12-15
reason: "The compiled row runtime replaces the Cell-based product contracts."
---

# ChatProfile

The part of a person's profile that FabriChat reads. It is not a record
FabriChat keeps: it is a view of the person's shared profile, which lives in
that person's own profile space ([shared profile
space](../shared-profile-space.md)), reached through a link.

```ts
// Shown for illustration only.
interface ChatProfile {
  /** The person's display name, if they have set one. */
  name?: string;

  /** The person's avatar: a URL or a glyph, if they have set one. */
  avatar?: string;
}
```

## How FabriChat uses it

A room links profiles and never copies them. A message links its author's
profile ([`ChatMessage.md`](ChatMessage.md)), a reaction its reactor's
([`ChatReaction.md`](ChatReaction.md)), and a member-set entry the member's.

A client shows a person by reading the linked profile when it draws, and redraws
when the profile changes. A person who changes their name or avatar is shown
with the new one everywhere, including on everything they sent before the
change. FabriChat stores no name or avatar of its own, so a name someone has
stopped using isn't kept in any room's history.

A profile also says whose it is: the person `profileOwnerOf()` names, by the
one rule every reader of a person's profiles applies
([`HOME_SPACE.md`](../../../common/conventions/HOME_SPACE.md)). Its name, followed
through every link, stays within the profile's own documents, and its label
names that person alone as the principal the profile represents. A profile
that is no one's names no one: a manager refuses a request that names a member
or a counterpart by it. A client compares the principal the profile's label
represents with a message's `authored-by` label to show the message as verified
(see [`clients.md`](clients.md#showing-a-room)).

A profile also says where to offer the person a room: its `inbox` points at
their share inbox ([`private-inbox.md`](../../../features/private-inbox.md)).
Only a manager reads that pointer, so it is not part of `ChatProfile`: a
manager offers a new room there when the request names the person's profile
(see [`ChatManagerOutput`](ChatManagerOutput.md#offers)).

## When a profile can't be read

A linked profile can be unreadable to a viewer: its space may not admit them, or
it may be unreachable right now. A client then shows the person with a neutral
placeholder, and never with a name from anywhere else. The message itself, and
whether it is verified, don't depend on reading the profile.

## Reading one another's profiles

Showing people from their profiles assumes that a room's members can read one
another's profiles. A profile space's access list decides that. The list a new
profile's space is created with grants everyone access, as [shared profile
space](../shared-profile-space.md#profile-space-identity) says, so anyone who
shares a room can read it.
