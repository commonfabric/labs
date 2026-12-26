# A space can be open to a group, and whoever joins the group gets in

Ana opens the space Cabin to Family. From then on, whoever is in Family can open
Cabin. Ben joins Family and gets into Cabin, and nobody has to add Ben there.
Carl leaves Family and loses Cabin too. A group can also be a list in a pattern,
such as the bakers of a shop. Somebody in a self-help group decides for each
space whether its readers may find out that they are in the group. This carries
out statements 2, 4, 5 and 9 of the guide.

Nothing in this plan is built, except where [Today](#today) says so. Nothing in
it was run or measured.

Four words have a fixed meaning here:

- A **group** is either the members of a space who have at least a stated role,
  or a list of people in an instance of a pattern.
- A **group entry** is an entry in the member list of a space that names a group
  instead of a person.
- A space is **open to** a group if it has a group entry for it. ("Following"
  means the releases of a pattern,
  [module 25](../../specs/compiled-row-runtime/25-releases-and-following.md).)
- Somebody who got into a space through a group **joins** it when they let its
  readers know that. To get into the group itself is to become a member of it.

**Decided by the owner** on 25 December 2026. The last column has the owner's
words.

| | Question | Decision | Words |
| -- | --- | --- | --- |
| 1 | When somebody joins or leaves Family, should Cabin follow by itself, or should Ana be asked each time? | By itself. So whoever manages Family decides who gets into Cabin | "Cabin follows Family" |
| 2 | Can a space be open to a list in a pattern, or only to the members of another space? | To both | "Follow lists too" |
| 3 | Is a list that opens a space protected like a member list? | No. A calculated list works too, a rule can let people in, and restoring an older state can bring somebody back | "Like any other list" |
| 4 | Does a label alone let Eve into Cabin, or must she be on Cabin's member list as well? | She must be on the list. Otherwise Eve sees "Nothing here", and Dan can no longer read his private note in Cabin after he leaves | "Cabin's list as well" |
| 5 | Can Ana let Eve in to one album only? | No. An entry covers the whole space, and the album moves into a space of its own. A Home needs "write only" | "'one album only' sounds complicated. what we need for home - write only - is much simpler. what if the album reads some other data in the space? how do you really draw the boundary. so it would be great if it was easy, but i'd say whole spaces only, i.e. move the album into a new space." |
| 6 | Does a list's own label count when somebody opens a space to that list? | Yes. Whoever opens the space must be able to see the list. Whoever writes there releases the fact that they are in it | "the label counts, and it makes me wonder whether there is a broader issue here that needs any write of a member from the >100k list to be confidential to salaries <=> those writers need to explicitly declassify that when they join. that opens a couple more design directions up, but i think that's necessary." |
| 7 | Must Ben join before writing only if somebody there can't see the list, or always? | Always, and joining an ordinary group counts for every space that is open to it | "i think always join first, but let's try to make the common case simpler. the salary example is computed from confidential data, the family one is manually managed. is there a way to reduce the friction in the latter?" Then: "Joining Family counts" |
| 8 | Does the group set who may know its members, or does each person choose when joining? | A simpler rule from the owner. The group has a setting: joining is transitive, or each member accepts each space | "Basically I wonder whether making it a group setting that joining is transitive is easier to explain and build. Basically a non-sensitive group would pick that, especially one intended for many spaces. And a sensitive would not, and members would have to manually accept every join (there it makes sense to disclose who else is in a space, as you propose, but it's a one-time snapshot)" |
| 9 | For a sensitive group: must Ana join before she can read, or only to write? | Only to write | "Join only to write" |
| 10 | Can a whole group own a space? | Yes, and at least one owner is a named person | "Groups can own" |
| 11 | If Family is opened to everyone, does that open Cabin to everyone too? | Yes. The button that does it names each space that opens with Family | "ugh, that's a really good example, and i don't like the complexity it adds, so i'm leaning to 'Cabin opens too'. i wonder whether we can mitigate that at a different layer, e.g. making sure Eve knows what she is doing here." Then: "Name each space" |
| 12 | Can one person be taken out of Cabin while Cabin is open to Family? | No. Entries only add | "No exceptions" |
| 13 | Should Ana's button say who can change the list that she opens a space to? | No. The texts belong to patterns | "leave it out, rather that's a user-space operation anyway and not shell UI, so we can't control the UI that way for now and eventually govern that via trusted UI, which might do that." |
| 14 | Can the sender of an offer to a Home see later what became of it? | No, as decision 5 says. The offer can name a place for the answer ([plan 10](10-membership.md), change 6) | "Offers: write only, but they can contain instance refs back to something mallory could read and by convention that's where results could be written." |
| 15 | Dan has a note in Cabin that only Dan may read, copies it into Dan's Home, and leaves Cabin. Can Dan still read the copy? | Yes. The member list decides who gets an answer from Cabin. It adds nothing to the label of a value that leaves. With this option the owner was also shown that a member can send something that is declared for everyone from Cabin to a public service | "Dan keeps the copy" |

The owner confirmed these consequences with "All six points fit":

- Groups in groups are looked up over any number of steps. A circle adds nobody.
  If one group on the way is not transitive, people join before they write.
- If Family's server is away, whoever was looked up within the last day goes on
  reading and writing in Cabin. So Carl, removed in that time, can write there
  for up to a day. Managing Cabin needs a current answer.
- If Ana leaves Family, Cabin stays open to it until an owner of Cabin ends
  that, although Ana no longer sees who is in Family.
- Joining also applies inside one space: if only the people on a private list
  can press a button, whoever presses it shows that they are on the list.
- A rule may copy from Orders into Cabin, which is open to Family, if Orders is
  open to Family too, or if everybody in Family can read Orders and whoever made
  the rule can see who is in Family.
- The names of the spaces on Eve's button come from `cf-access` (plan 10), which
  patterns place. There is no other rule about texts.

**Assumes,** because nobody has decided it:

- _Joining, as defined above, is a release, so it needs evidence_ (statement 9
  of the guide). Accepting an invitation needs none, as the owner has decided
  (plan 10). An invitation that was accepted without a press or a command gives
  the membership and not the release, and the person is asked with their first
  write. Otherwise a page could release, without a press, that somebody is in a
  group.
- _A group without the setting is not transitive._ A list in a pattern has no
  setting, because nobody accepts an invitation to it.
- _An owner of Family can end that Cabin is open to Family,_ from the list that
  Family keeps ([below](#opening-a-space-to-a-group)). Otherwise only an owner
  of Cabin can.

## Today

Paths are in `runtime/core/`.

| What | Where | State |
| --- | --- | --- |
| An entry names a person or `everyone`, and gives one role. The role of a person is the greater of the two, and `everyone` never gives `owner` | `store/src/members.rs`, `exec/src/roles.rs` (SPACE-9 to 11) | Built |
| Each change of a member list is recorded, and no undo or recovery reverts it. `grant`, `revoke` and `delete` need a press on a surface of the shell, a terminal or a native app. Accepting an invitation and leaving need no evidence, but an agent is refused | SPACE-9, 18 to 20 | Built. Plan 10 lets patterns draw the controls, and lets agents accept and leave |
| Somebody without a role gets the answer of a missing space, in equal bytes, whatever a label says. This also holds for a value or a file of the space on a page elsewhere | `Peer::access` and `read_access` in `server/src/directory/routing.rs`, `may_read` in `directory/files.rs` | Built. Decision 4 keeps it |
| A publication for everyone, that is, the releases of a pattern, is read without a role | `publication` in `directory/routing.rs`, view 16 in `directory/views.rs` (module 25) | Built, and stays |
| Somebody with the role `sender` gets the outcome of their own event. They can read a single row that names them if they have its address, and cannot subscribe to an instance | `sender_may_read_row` in `exec/src/space_instance/sender.rs`, `can_read` in `directory/application/subscription.rs` | Built. No code gives anybody this role in a Home |
| The label `Space(S)`, looked up when somebody reads | Changes 1 to 4 of plan 2, change 6 of plan 9 | Planned |
| A label that names a list, looked up when somebody reads | [specs#174](https://github.com/commonfabric/specs/pull/174) (draft) | Planned |
| `UserRole<"baker">` in a stored label | `compiler/src/types/annotations.rs` | Built. It stores the people of that moment, which specs#174 changes |
| Which spaces have to hear about a change elsewhere | `rule_sources`, `rule_cuts` in `server/src/directory/catalog.rs`, on one server | Built, for rules |
| A new version is sent to another server after a commit | `server/src/peer_protocol/`, renewed every 5 seconds, valid for 15 | Built, for exports |
| An invitation ends when its issuer stops being an owner | `Event::owner_loss` in `store/src/invitations/journal.rs`, called when an entry changes | Built, for entries of people only |
| `delete` and the rule for the last owner ask for another owner | `owners` and `other_owner` in `exec/src/space_instance/verbs.rs`, `change_member` in `store/src/members.rs` | Built, for entries of people only |

## Target

### Who gets an answer

A space answers only the people who have a role in it. A label can narrow who
reads something among them, and lets nobody else in. One place checks this: the
function that computes the access of a session (check 1 of the guide), before
the server opens the space. No label, row or view is looked at. Everybody else
gets the answer of a space that does not exist: "This page does not exist, or
you cannot open it." There are four exceptions, each for one kind of message:
the preview of an invitation, `redeem`, a verb that declares `"anyone"` (plan
10), and a publication for everyone, without which no space could get the
releases of a pattern from a space that its owner is not in. Somebody without a
role who sends an event to a verb for `"anyone"` gets the outcome of that event,
and reads nothing afterwards (decision 14).

A row belongs to whoever added it (plan 13), and that stays. Dan's private note
in Cabin names Dan as its only reader. While Dan is in Cabin, Dan reads it, and
nobody else does. After Dan leaves, the label still names Dan, but Cabin does
not answer Dan any more. Nobody can read the note then. If Dan comes back, Dan
reads it again. A copy that Dan put into their Home before stays readable there,
because its label names Dan and Home answers Dan (decision 15). A copy of an
ordinary text of Cabin does not, because its label says "in Cabin" (plan 2).

### One lookup

```rust
enum Group {
    /// Whoever has at least this role in the space.
    Members { space: SpaceId, at_least: Role },
    /// An input, a stored field or an output of an instance (specs#174).
    List { instance: ExternalInstance, member: Side, list: Name },
}
enum Subject { Principal(PrincipalId), Everyone, Group(Group) }

/// How a person is in a group.
enum Way {
    /// Only because everyone is in it.
    Everyone,
    /// The person has released that they are in it (see "Joining").
    Joined,
    /// The person has not joined this group.
    NotJoined(Group),
}
enum Answer {
    /// Every way that exists, each with its oldest confirmation.
    In(Vec<(Way, Time)>),
    NotIn,
    /// The server that has to be asked.
    Unknown(MlDsa65Did),
}
fn lookup(person: PrincipalId, group: &Group) -> Answer;
fn everyone(group: &Group) -> Answer;
```

Member lists and labels use the same lookup. So `Space(Cabin)` in a label and
Cabin's member list always agree. It asks about one person by key and never
returns the list.

**The role of a person in a space** is the greatest of these:

- the role of their own entry;
- the role of `everyone`, at most `writer`;
- for each group entry whose group they are in, the role that the entry gives,
  at most `writer` if they are in the group only as part of `everyone`.

Joining does not change the role. Otherwise somebody who has not joined could be
missing from a further group that asks for the role `writer`, and could not even
read there.

**Circles.** A question is "is this person in this group with this least role".
On one server, the lookup starts with the own entries and `everyone`, and
repeats until nothing changes. Roles only grow, so it ends. A circle alone adds
nobody, and two ways that lead to the same group both count. Between servers,
see [Other servers](#other-servers).

One function computes the role (SPACE-15). It returns each way into the space
with the role that this way gives, and does not combine them: somebody can be a
reader through a group that they have joined, and a writer through one that they
have not. Today more places compute the role from the entries, and change 3
lists them.

### Opening a space to a group

`space().give({ to: { members: family, atLeast: "reader" }, role: "reader" })`
and `space().give({ to: { list: shop.bakers }, role: "reader" })` add a group
entry. The act needs the role `owner` and evidence, as every `give` does. The
spellings are placeholders, as in plan 10. `cf-access` draws "Whoever is in
Family, now and later · can read · Cabin". If everyone is in Family, it draws
"Everyone, through Family".

**Whoever opens the space has to be able to see the group's list.** Without
that, Mallory could calculate a list "earns more than 100,000" from salaries
that only Helen may read, open a sign-up page to it, and learn about each person
who signs up. A calculated list has the limits of everything that it was
calculated from. Mallory's `give` is refused at once with the reason `label`.

With `give`, Helen releases two things: to the readers of the space, that it is
open to this list, and to each person on the list, that they are on it, because
they see that the page opens. Helen does not release to others who is on it.
Each person does that for themselves.

**The group's space keeps a list of the spaces that are open to the group.** The
server of Cabin registers the group entry with the server of Family when it is
made. That server checks that Ana may see the list, and stores one row: Cabin,
the least role, who opened it, when, and the limits that the list had then.

- A member of Family who has the least role can read the row, because they get
  into Cabin anyway. Each viewer reads Cabin's name from Cabin.
- If the list gets a further limit later, for example because an update of its
  pattern calculates it from salaries, the entry admits nobody until somebody
  who can see the list opens the space again. That Ana later leaves Family
  changes no limit of the list, so Cabin stays open.
- No undo, recovery or restore reverts these rows, as for the member list.
- At most 1,000 spaces can be open to a group, and an owner of the group's space
  can remove a row.

**Who sees what opens.** If Eve gives `everyone` a role in Family, `cf-access`
draws "Also opens: Cabin, Recipes" (decision 11). It goes on through the spaces
that are open to Cabin, and so on. Eve can read all these rows, because each of
the spaces is open to Eve too. The signed act carries a digest of the spaces
that the control showed. If another one was opened since, the act is refused
with the reason `evidence`, and the page shows the new list. The control draws
the same names when Eve invites Finn, or opens Family to another group.

### Joining

If Ana writes in Walks, and got in only through Self-help, everybody who reads
Walks can conclude that Ana is in Self-help. So this fact is one of the things
that decided the write, and the readers of Walks have to be allowed to know it
(statement 2).

- _The fact_ "Ana is in this group" has fewer limits than the list: Ana may read
  it, and so may whoever can read Ana's place in the list. So Ana can release
  it, and it tells nothing about the others. Helen's release does not replace
  Ana's.
- _Joining_ is a grant by Ana for this fact (statement 5). It is an act of its
  own, `Join { space, group }`, beside those of plan 10, and `cf-access` draws
  it: "Everybody who reads Walks, now and later, sees that you are in
  Self-help."
- _Not transitive:_ Ana joins each space with one press. The grant is for the
  readers of that space, now and later, so nothing asks again when Dan gets in
  afterwards. It is stored in Walks.
- _Transitive:_ whoever accepts the invitation to Family with a press or a
  command, on a control that said so, grants the fact to the readers of every
  space that is or will be open to Family. There is no further question. The
  grant is stored in Family, beside the entry. It also covers a space that is
  open to Cabin, if Cabin is transitive too.
- _Whoever has no grant_ reads, and nobody notices. A write that others can see
  is refused with the reason `label`: "Whoever reads Walks would see that you
  are in Self-help. Join first." This also holds for a verb that every reader
  may call, and for an event that a guest frame sends by itself. A write that
  only Ana sees, such as a filter of Ana's own, works.

| Case | What happens |
| --- | --- |
| Somebody was in the group before this was built, created it, or was added by an owner | They are asked once, with their first write. In a transitive group, that press counts for every space |
| Ana withdraws the grant | Ana reads only. What Ana wrote stays |
| Ana leaves Self-help | The grant ends too. If Ana comes back, Ana is asked again |
| Family becomes not transitive | The transitive grants stop counting, and each space asks once |
| Ana reads Walks through a group that Ana has joined, and could write through one that Ana has not joined | A verb for readers goes through. A verb that asks for `writer` is refused, if others can see what it writes, until Ana joins through the second group too |

No grant is needed for a person's own entry, because every reader of a space
sees its entries, nor for somebody who gets in as part of `everyone`.

**Before joining, Ana sees who is there:** the entries, the names of the groups,
and the people who have joined. The page also says that others in these groups
can read without being named. Whether somebody has not joined is known only to
that person. Otherwise Ana's page would name people who were told that nobody
notices them.

**Inside one space** the same holds for a field or a verb that only the people
of a list may write. If everybody who reads the field may read the list, nothing
changes. If the list is private, whoever is on it joins once.

Patterns place these controls and write everything around them.

### Owners

A group entry can give `owner`. Then more than reading goes with the group:
saving patterns, inviting, deleting.

- One owner at least has an entry of their own. The last one cannot leave or be
  removed (SPACE-13), also while a group owns the space.
- `delete` by the only named owner is refused while a group has the role
  `owner`. So two questions are needed, "another named owner" and "any other
  owner".
- Every act of an owner needs an answer that was confirmed for this act. If the
  group's server is away, the act is refused with "unavailable".
- An invitation checks the role of its issuer when somebody uses it, not only
  when an entry changes. If the issuer left the group and came back, an
  invitation that nobody used in between works again. For owners with an own
  entry it ends for good, as today (SHARE-7).
- Whoever is an owner at that moment, by an own entry or through a group, does
  what module 25 lets an owner do: save, apply a release, follow, unfollow. A
  follow goes on when the owner who recorded it stops being one (FOLLOW-12),
  also because they left the group. Any other owner can end it. The view
  `follows` shows the present role of whoever recorded it.

**Leaving and removing.** Ben has an own entry in Cabin and is in Family. If Ana
removes Ben's entry, Ben still gets in (decision 12). So `cf-access` draws
"Removes Ben's own entry. Cabin is also open to Family." It does not say whether
Ben is in Family, because Ana may not know that. `leave` without an own entry
withdraws the grant and is not refused. Ben can still open Cabin.

### Other servers

- _Registering_ goes through `outgoing_calls`. If Family's server is away, the
  entry says "waits for Family's server" and admits nobody yet.
- _Questions for a member list._ Cabin's server asks about one person, because
  Ana opened the space. Family's server returns an answer only for registered
  spaces. The person signs nothing for it. So a rule of Ben goes on running in
  Cabin if Ben has opened no page for a month.
- _Questions for a label_ need no registration. If a copy with the label
  `Space(Family)` lies in a space that is not open to Family, the person who
  reads it signs the question, as plans 2 (change 3b) and 9 (change 6) say.
- _Notices._ A question about Carl leaves a note at Family's server for as long
  as the answer may be used, which is one day. When Carl leaves, one notice goes
  to each server that asked about Carl. No server hears about anybody else.
  After an interruption, the asking server names the last notice that it has,
  and gets what it missed. Nothing is renewed every few seconds, unlike an
  export.
- _Circles over two servers._ Stored answers could confirm each other forever.
  So a server adds a random number for the question that it is working on when
  it asks a further server. The number names no space. If a question arrives
  with a number that the server itself added for the same question, it leaves
  out this one way and says so. Own entries, `everyone` and the other ways still
  count. An answer "not in" for which a way was left out is not stored. An
  answer "in" carries the time of the oldest confirmation that it rests on, so
  days do not add up.
- _Current answers._ These need an answer confirmed for the act: every act of an
  owner, a release, deleting, and "everyone may read this" before a value goes
  to a public service.

### What a person sees

| Situation | What they see |
| --- | --- |
| Ben joins Family | Cabin opens. Family's page can list it, from the list of open spaces |
| Carl leaves Family while Cabin is on the screen | The page closes, as when an entry is removed |
| Ana of Self-help opens Walks | The page. At the first write: who is there now, as far as they are named, and "Join" |
| Family's space is closed, updating or on a server that is away. Ben had access at the last answer | For a day, nothing changes. Then "Waiting for Family's server." Ben did not lose the access, and the page opens again by itself |
| The same, and the person was never let in before | "This page does not exist, or you cannot open it", as for a stranger. Otherwise the answer would tell that Cabin exists and is open to a group. The page opens by itself if the lookup lets them in |
| Family is deleted | Nobody is in it. Own entries still count |
| Mallory opens a space to a list that they may not see | "You can open a space only to a list that you can see." |

## Changes

Tests run with the place as a parameter where that is possible (`places`, plan
9): one space, two spaces, two servers. Sizes are estimates.

| Change | Needs | Lines | Tests | A person notices |
| --- | --- | --- | --- | --- |
| 1. A label lets nobody into a space | nothing | +150 | Eve is named in a label in Cabin and has no entry: the page, a reference on a page of Eve's own, a file and a read by an agent all return the bytes of a missing space. Dan adds a private note, copies it into Home, leaves, reads the copy and not the note, and comes back. A space still gets a release from a space that its owner is not in | nothing |
| 2. Servers read group entries | nothing | +280, −60 | A store with a group entry opens, is backed up and restored, and the entry gives nobody a role. A pattern that was compiled before does not get the entry from `members()` | nothing |
| 3. One lookup, on one server | Change 3a of plan 2 | +550, −150 | `exec/tests/`: three groups in a row; a circle of three; two ways to one group with different roles; readers of Family write in Cabin, and writers of Cabin own Family; `everyone` in the middle; a list with 10,000 people read by key. The same question from a label and from a member list | nothing |
| 4. Opening a space to the members of another | 2 on every server, 3, change 4 of plan 2, changes 2 and 3 of plan 10 | +850, −60 | `live_multi_space.rs`: Ben joins Family and opens Cabin, Carl leaves and Carl's open page closes. Mallory cannot open a space to a group that they cannot see. A stranger gets equal bytes with and without a group entry. A press for `everyone` is refused if a space was opened after the control was drawn, also one that is open to Cabin. Family is recovered to a state from before, and Cabin stays open | "Ben joined Family" is all that Ana has to do |
| 5. Joining | 4, change 5 of plan 2, change 2 of plan 3 | +700, −50 | Ana reads Walks and Dan's page does not change. Ana's write is refused, also from a guest frame and through a verb for readers, and is stored after "Join". A button that says something else is no evidence. Ben accepted Family's invitation with a press and writes in Cabin at once. Finn, whom Eve added, is asked once for all spaces of Family. Ana leaves, comes back, and is asked again. Ana has joined as a reader, and a verb for writers is refused although a second group would give the role. In one space: a verb for a private list | They can write through a group, and decide who learns of it |
| 6. Groups that own | 5 | +400, −90 | An owner through Family saves a pattern, invites and follows. Removed from Family, they cannot, and their open invitation admits nobody. The last named owner cannot leave while Family owns. `delete` is refused while a group owns | A family runs a space together |
| 7. Lists in a pattern as groups | 5, and the labs change for specs#174 | +500, −40 | A stored list and a calculated one. The list with salaries. A rule adds a baker, and the baker opens the space. Restoring an older state brings a baker back. An update calculates the list from salaries, and the entry admits nobody. A list that would depend on who looks cannot be a group | "Open to the bakers" |
| 8. What decided a write, between two open spaces | 4, change 5 of plan 2 | +300, −20 | The rule from Orders into Cabin in its two cases, and refused otherwise. Somebody joins Family who cannot read Orders, and the next copy is refused with that reason | A rule between two family spaces works, or says what is missing |
| 9. Groups on another server | 4, change 6 of plan 9 with change 3b of plan 2 | +700, −50 | `two_servers.rs`: the tests of 4 and 5; away for less and for more than a day (test clock); a circle over two servers in which Carl was removed; two ways over two servers to one group; a missed notice; no answer for a member list that is not registered, and an answer for a label | A group works for spaces of friends elsewhere |

1 and 2 can start now. 6 to 9 do not need each other.

1. **The closed list.** The code already does it, so this change adds the tests
   that keep it, and changes the specifications ([below](#specification)). The
   role stays beside the label for a row (plan 15, change 3) and for the bytes
   of a file (plan 9, change 5). `cfc::resolve` gives `Space(here)` only to a
   place without a declaration, so the label of Dan's note names Dan alone. From
   change 4 of plan 2 until change 6 of plan 3, a call adds `Space(Cabin)` to
   every argument that may come from stored data, so Dan cannot read the copy
   after leaving. Change 4 of plan 2 takes this step out of the test, and change
   6 of plan 3 puts it back.
2. **Reading.** `Subject` in `store/src/schema/admin.rs` and its key in
   `members.rs`, the snapshot, `authority_log`, backup and the restore journal.
   A server from before refuses such a store with "Invalid member subject". So
   no code writes an entry until every server has this change. `members()` gets
   a field `group`. A plan that was compiled before does not get group entries
   at all. It would take an entry without `subject` for `everyone`, as the
   pattern `system/profile` does, and offer to end a role that `everyone` does
   not have.
3. **Lookup.** `lookup` beside `role` in `exec/src/roles.rs`. These places
   compute a role from the entries today and call it instead: `Members::me` for
   the view `me`, `PublishedRoles` (`exec/src/space_instance/published.rs`), and
   `own_role` (`store/src/invitations/records.rs`), which guards changes of
   members, following and invitations. `Live` answers from the member table of
   the group's space. A change there evaluates the pages of the one person in
   the spaces that asked, through the edges that `rule_sources` has for rules. A
   label that names a list (specs#174) calls the same function.
4. **Opening.** `give` and `take` for a group, `cf-access`, the register and its
   view on the space instance, and the check of the list. A space has at most
   100 group entries, tested when one is made, with the reason `limit`. So no
   later change in a group locks somebody out. This change needs values that
   leave with `Space(S)` (change 4 of plan 2), because a list of people would
   leave out whoever is in the space through a group. Until change 5, whoever is
   in a space only through a group reads, and each event of theirs that writes
   something others can see is refused with "not supported yet". If change 5 of
   plan 2 has landed, change 8 lands together with this one. Until then nothing
   would say whether a rule may write into a space with a group entry.
5. **Joining.** An event uses a way that the person has joined, if that way
   gives the role that the verb asks for. If only another way gives it, the
   label of the fact "this person is in this group" counts as a condition around
   the whole handler. Change 5 of plan 2 then refuses what it has to, and there
   is no second check. A role that a view or a handler reads, such as `me`, has
   the label of the way that gives it. No undo reverts a grant. The setting
   `joining: "transitive"` belongs to the group's space, and an owner changes it
   with evidence, because it changes what later members release.
6. **Owning.** `owner_loss` stays for entries. `redeem` also asks for the role
   of the issuer. `other_owner` becomes two functions, and `change_member` in
   the store counts named owners only.
7. **Lists.** The entry names the instance, the side and the list. It contains
   people, and no groups. The list is evaluated for nobody in particular. A
   calculated list is evaluated again when its sources change, and its result is
   stored by person, so a lookup is one read.
8. **Which rules may write.** Plan 2 stores what a rule copies from Orders into
   Cabin if every reader of Cabin can read Orders. A group entry of Cabin passes
   in two cases. In the first, Orders has an entry for the same group with the
   same or a lower least role, and that entry lets them read. In the second,
   each person in the group can read Orders, and the person for whom the rule
   runs may see the list. Without the last condition, the refusal would tell
   that person about others whom they may not see. Whoever reads Cabin notices
   that the copies stop when somebody joins Family who cannot read Orders
   ([Open](#open)).
9. **Other servers.** The messages "register", "ask" and "notice" in
   `cf-peer/1`, and the answers on disk with their time.

## What was rejected

| Alternative | Why not |
| --- | --- |
| Cabin keeps names, and Ana is asked about each change | Three spaces and ten people are thirty entries, and Carl stays until Ana presses |
| A rule copies the names into Cabin | If the rule cannot run, Carl keeps the access with no end date. Everybody in Cabin could read who is in Family |
| Only spaces can be groups | A shop would need a space that repeats its list of bakers |
| A protected type for lists that open spaces, with evidence for each change and no undo | The owner preferred one kind of list. Who may change a list is what the pattern declares for it |
| Labels alone decide, and a space answers everybody | Any row might be labeled for a stranger, so the server has to open the space and search it for each of them. How long that takes shows that the space exists and how large it is |
| An entry for one page of a space | Nobody can say what belongs to a page that reads other data of the space |
| The address of a list is enough to open a space to it | The list with salaries, [above](#opening-a-space-to-a-group) |
| Asking to join only if somebody in the space cannot see the list | Whether a person is asked would change with who is there. The owner preferred that everybody joins, with the setting for ordinary groups |
| Each person chooses when they join a group who may learn of it | More to explain than one setting of the group |
| Joining before reading | Nobody notices a read, so no label asks for it |
| Only named people own | A family could not run a space together |
| `everyone` in Family does not open Cabin | "Whoever can read Family" would mean one thing in a label and another in a member list |
| One general sentence on Eve's button | It does not tell Eve which spaces are concerned |
| An entry "not Ben" | A second kind of entry, and a rule for which of the two counts. It can be added later |
| Everything that leaves Cabin stays limited to its members | Dan would lose a note of their own by leaving. Something that is declared for everyone would need a release before a public service gets it |

## Open

| Question | Assumed | Otherwise |
| --- | --- | --- |
| The points under **Assumes** | see there | see there |
| Everybody in Cabin sees a row, and one field of it names only Dan as its reader. Dan copies this field into Home and leaves Cabin. Does the copy also have the limit of the row, "in Cabin"? Plans 2 and 4 do not say | No. That the row exists is part of what decided the write, and is checked at that moment. So decision 15 covers this copy too | It has, and the copy closes when Dan leaves |
| Dan is in Cabin and not in Family. In the second case of change 8, Dan can notice from the copies that stop that somebody joined Family who cannot read Orders | Whoever opened Cabin to Family released that, as part of "Cabin is open to Family" | Only the first case is allowed |
| How a page moves into a space of its own (decision 5). No plan has it. Photos with the label "is in Cabin" have to be released to the new space by the press that moves them. Who wrote them, the history, the old address and what Cabin shows in the old place are not designed | It gets a plan of its own | |
| Who reads a field that names a person in the same row, such as `author` | The person is stored when the row is added, if the field cannot change | The label points to the field and is looked up, which an assignee who changes would need |
| How an author writes "the members of Family with at least the role `writer`" as a limit, or as a release to them (plan 2, Target) | One form for both, `MembersOf<"family", "writer">` | Two forms |
| A space is open to Family, and a pattern in it has a source that Ben may not read. Plan 11 compares the readers at an invitation, and Ben joins Family without one | The [proposal in plan 11](11-settings-and-source.md#proposal-no-check-at-an-invitation): Ben gets in, and sees "Not shown to you" in the place of that pattern | Joining Family is refused, or the pattern stops for everybody |

## Stored data and running clients

- Existing entries, invitations and links do not change.
- Change 2 has to be on every server before change 4 is deployed on any. A
  server that goes back to a build from before change 2 cannot open a space with
  a group entry.
- A pattern that lists the members has to be compiled again to show group
  entries. Until then it leaves them out. `cf` and the shell show them from
  change 4 on.

## Cost

Estimates, not measured.

- One row of less than 200 bytes in the group's space for each space that is
  open to it, written when that starts and when it ends.
- On one server, a session does one read from memory for each group entry, until
  one gives the highest role. Reads of rows cost nothing more.
- Another server is asked once a day for each person who comes, and sends one
  notice for each server that asked when the answer changes.
- When Carl leaves, only Carl's pages are evaluated again. No label and no row
  is written.
- Case 2 of change 8 looks up everybody in the group. Keep the result until one
  of the two member lists changes. Measure it with 1,000 people.

## Risks

| What could go wrong | What prevents it, or shows it |
| --- | --- |
| Whoever can edit a list in a pattern lets people into a space | Decided. The declaration of the field says who may write it. The view of open spaces shows what depends on the list |
| A restore of an old state lets a former baker in again | Decided. The member list of a space keeps its protection (SPACE-9) |
| A server keeps answering for somebody who was removed | One day at most, and the random number for circles |
| A dishonest server registers a space for a group that nobody there can see | The group's server checks the statement of whoever opened the space (change 6 of plan 9) |
| A pattern makes somebody join with a button that says something else | The press counts only if `cf-access` drew the act inside the control |
| Somebody registers many spaces to fill the list of a group | They have to see the group's list. The number is limited, and an owner can remove a row |
| Eve opens Family to everyone and overlooks Cabin | The control names the spaces. Data that a public service received cannot be taken back |
| Time and counters show that a list was asked | An open problem of CFC (§14.3), as everywhere |

## Specification

**CFC**, one pull request, G in [plan 15](15-specification-and-cleanup.md). It
follows specs#174, and it changes prose, pseudocode and Lean:

- §3.6.1: a space answers only principals who have a role in it, whatever the
  label of a value says. The exceptions are those above. This condition is no
  part of the label, so a copy in another space does not have it.
- §3.6.2 and §4.9.3: an entry of the member list can name a group. The role is
  the greatest over all ways, as under [One lookup](#one-lookup).
- §3.6.3 and §8.12: the fact that admitted a write joins what decided it.
  Joining is a grant for this fact.
- §3.6.3: opening a space to a group needs that whoever opens it may read the
  group's list, with the limits of everything that it was calculated from.
- §8.12.5: the two cases of change 8.

**Here**, with the changes in brackets:

- Module 21: SPACE-9 and the type `Subject` (2, 4), SPACE-10, "rows whose label
  names it" (1), SPACE-11 (3), SPACE-13 and 22 (6), SPACE-16 with the view of
  open spaces (4), SPACE-18 (4).
- Module 23: SHARE-1, which also names a grant to a person as a way in (1), and
  SHARE-7 (6). The row "Share one row or one view with a person who is not a
  member" goes (1).
- Module 12: XSPACE-6 names the role beside the label (1), as plan 15 says.
  XSPACE-65 (9).
- Module 25: publications as an exception (1). LABEL-110 (3), LANG-129 (2).
- The guide: statements 2, 4, 6 and 9 say this already.
