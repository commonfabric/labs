# Any pattern can invite somebody, and one press on what it shows is enough

An owner presses "Invite" on a control that shows "Ben · can read and change ·
Family", in whatever pattern draws it, and Ben is a member. No dialog with
identifiers follows. "Invite Ben to Family", said to an agent, does the same.
The pattern at the root of a space manages its members. The sidebar shows Home,
with a person's spaces and invitations. A stranger can send an offer to a
person's Home, because its pattern declares that anyone may. This carries out
statements 4, 6, 8, 9 and 12 of the guide.

**Decided by the owner:**

- Any pattern may show "Invite Ben to Family". The control says that Ben can
  then read everything that is already there. A command to an agent is enough
  too.
- Leaving a space, joining it and withdrawing an invitation need no evidence.
  Whoever may call them may do it. If leaving ever needs more, `enough` of plan
  8 says so, as for every other act.
- Patterns manage members, and the runtime adds no text and no rule. If everyone
  may write in a space and one person is set to "can read", that person can
  still write. A root pattern that wants something else, or wants to say so,
  does it.
- Home is private by convention. Its pattern offers no "Invite" for itself, and
  what a person shares goes into a space of its own. The runtime does not know
  about the convention, so the `is_home` tests go.
- An offer to a Home is write only. Its sender learns that it was sent, and
  cannot read afterwards what became of it. The offer can name a place where the
  answer goes (change 6): "Offers: write only, but they can contain instance
  refs back to something mallory could read and by convention that's where
  results could be written."

**Assumes,** because nobody has decided it: whoever can read the place that an
offer names sees the answer, and not only the sender of the offer. The sender
could pass the answer on anyway. Otherwise an answer goes only to a place that
nobody but the sender can read.

## Today

Paths are in `runtime/core/` unless they start with `shell/`, `lib-shell/` or
`client/src/`, which are in `runtime/`, or with `patterns/`.

**The space instance** (`exec/src/space_instance/`) holds the members and has 20
verbs (`SPACE_VERBS` in `store/src/schema/admin.rs`). No pattern's handler can
call them (LANG-125, SPACE-21). `SpaceInstance::invoke_in` decides:

| Verb | Role | Evidence today |
| --- | --- | --- |
| `grant`, `revoke`, `invite` | owner | the signed act |
| `delete` | the only owner | the signed act, or none for a space that nobody else can read, from the person's own key (SPACE-26) |
| `withdraw`, `recover` | owner | none |
| `leave` | an entry of one's own | none |
| `redeem` | none | none |

**Two kinds of evidence.** A press in a pattern gives `Authority::Reviewed`
(`protocol/src/interaction.rs`), which `verify_gesture`
(`server/src/directory/gesture.rs`) compares with the template and the values
delivered, including the ordered list of acts. The shell, terminal and native
surfaces can sign a space act in `Authority::Space`. `Live::signed_space`
authenticates the event. The kernel compares the act with the change and
checks the owner's role. The commit spends the act in `review_nonces`.
Agents can redeem, leave, withdraw and recover within their delegation.

**What a person sees.** A pattern draws `cf-space-act` with an act and the name
of a "result verb". The shell opens its own dialog with 32-byte identifiers,
performs the act, and then sends the result verb. If it stops in between, the
space and the pattern's rows differ until a run that Home stores is resumed.
`cf-principal-input` accepts only a typed identifier.

| Where | What |
| --- | --- |
| `shell/src/row/members.ts`, `?panel=members` | List, grant, revoke, invite, withdraw, link |
| `shell/src/row/space-act.ts`, `lib-shell/src/row/space-run.ts` | The dialog, creating a room in seven steps (shown as JSON), resuming |
| `shell/src/row/panels.ts` (`populateSidebar`) | Spaces, leave, offers, pending runs, "Acting as" |
| `shell/src/row/directory.ts`, `membership.ts`, `leave.ts` | Home's verbs by name, and two relation numbers of Home's plan |
| `shell/src/row/join-link.ts` | Preview and join. The secret of a link never enters an event journal |
| `mintPersona` in `lib-shell/src/row/connection.ts` | Creates a persona and a public profile space |
| `client/src/boot/history.ts` | "Recover space to this point" |
| `cf space …` (`cf/src/args.rs`, `client/src/calls.rs`) | All verbs, with "Type yes to confirm" for four |
| `patterns/system/`: `loom`, `profile`, `home`, `fabrichat/main`, `fabrichat/manager` | Nine uses of `cf-space-act` |

Home's page also lists offers and spaces, without buttons for them.

**`sender`** is a fourth role, below `reader`. A verb declares it with
`AdmitsSender<T>`, and the space needs an entry `everyone: sender`. No code in
the shell or in `cf` adds that entry to a Home, so "Send offer" to a stranger
fails. The role has its own read rule (`sender_may_read_row`, because a row of
the space has an empty label today). A sender's write follows the same label
rules as a writer's. The space checks the sender's role again at commit. After
change 1 of plan 5, two verbs need it: `offer` in Home, for strangers, and
`join` in Loom, for readers.

## Target

**Members are data with a declared evidence.** The relation of members asks for
the role `owner` and evidence that names the act, as CFC §3.6.3 does. The kernel
gets one function for all callers:

```rust
enum Act {
    Give   { space: Id, to: Subject, role: Role },
    Take   { space: Id, from: Subject },
    Invite { space: Id, terms: Terms, id: Id, secret: Option<Digest> },
    Delete { space: Id },
}
/// What a `cf-access` in the pressed control showed, what a person confirmed on
/// a command line, or what an agent does. Signed by the key of the session. An
/// agent's session sends it only together with a `Stated` (plan 8).
struct SignedAct { act: Act, event: Id, until_ms: u64, signature: Vec<u8> }

fn permits(change: &Act, role: Option<Role>, shown: &[SignedAct])
    -> Result<(), Refusal>;
```

The change has to equal an act that was shown. The role is looked up at commit,
as it was before the event. `review_nonces` records a used act in the commit of
the change until the act ends, so a server that forwards it cannot send it
again. It ends after one day, because a call may wait that long (plan 9).

**What the control shows.** One component of the library, `cf-access`, draws one
act, on a background of its own with readable colors. The compiler and the
verifier require that each disclosed value of the type `Access` is the `value`
of one `cf-access` inside the control. This is a rule about a type: the runtime
draws such a value, and not the pattern.

| Part | How it is drawn | Not enough |
| --- | --- | --- |
| Person | The face and name of labs#11033, from the viewer's own names or a proved profile. Otherwise "Not known to you" and the last six characters | A name in the pattern's own text |
| Role | "can read", "can read and change", "can do everything, also remove you" | `writer` |
| Space | The viewer's own name for it, otherwise its title | An address |
| Audience | Fixed: "and everything already in it" | |
| Link | "Whoever opens the link, up to 20 people, until Friday" | |
| Other acts | "Remove Ben from Family", "Delete Family, for all 5 members" | |

Whether a press counts is the rule for every press (CLIENT-65): the
component that names the act is inside the pressed control, and everything
inside the control is visible and uncovered. A press is canceled if the control,
its row, an act or a disclosed value changes while the pointer or the key is
down, also if the old state comes back. A control may hold several acts.

**How an act gets its person, role and space.** They are ordinary values.
`cf-person-input` (labs#11033) finds a person by name or address and gives a
`Principal` when one is picked. If nobody matches, the pattern offers a link.
The space is a reference to any instance in it, or the pattern's own space.

`space()` and `space(ref)` give a handler the verbs, as in
`space().give(access)`. In one space the handler's other writes are in the same
commit. The spellings are placeholders.

**Evidence, whoever sends the event:**

| Act | Needs |
| --- | --- |
| `give`, `take`, `invite`, `delete` | The press that showed it, the command that a person typed and confirmed in `cf`, or the statement of their agent (plan 8, change 9). The exception for a space that nobody else can read (SPACE-26) goes with plan 8 |
| `redeem`, `leave`, `withdraw`, `recover` | Nothing. The role decides, and an agent may do it within its delegation. The last owner cannot leave, as today. `recover` changes no member (SPACE-9), and a further recovery undoes it |

**A link** works as today. `cf-access` makes the secret and the identifier when
the person presses, the signed act carries the digest, and the server stores
only that. `invite` takes both from the signed act, so the pattern never sees
the secret. The page shows the link once. To share again, the issuer makes
another one. `redeem` in a handler takes an invitation that names the person. A
link opens the shell's join page, so its secret enters no event journal.

**Who may send to a verb.** A verb declares `"anyone"`, `"reader"` or `"owner"`;
without that, the role follows from its writes. Somebody without a role gets the
outcome of their own event from the space, and nothing else. What arrives has
the readers that the field declares: for an offer, the members of this space or
the person who sent it. That person cannot read the offer in this space, because
the space does not answer them. The declaration lets a pattern send back to them
what they sent (change 6). The limits on number, size and rate stay.

**What no longer exists:** see "Removed" below. Creating a space in a handler
belongs to plan 9. Until then `space-run.ts`, `cf-space-act` for creating, and
Home's `protocolRuns` stay.

## Changes

| Change | Needs | Lines | Removed | Tests | A person notices |
| --- | --- | --- | --- | --- | --- |
| 1. Draw a person, a role and a space | labs#11033 | +650 | nothing | In the browser: a press on a control counts only if its `cf-access` is legible and does not change during the press, as for a disclosed value (`client/src/render/visible.ts`); a name in the pattern's text does not change what `cf-access` draws; an unknown person reads "Not known to you"; a theme variable and an inherited color change nothing | Names where they now read identifiers |
| 2. One check for an act | Change 1 of plan 3 | +600, −400 | `ReviewEvidence`, `SpaceProof` | `exec/tests/space_instance.rs`, `server/tests/space_admin_wire.rs`: another person, role or space is refused; a server that forwarded an act sends it again after a `take`, and is refused; a writer is refused with the reason `role`; an agent redeems, leaves and withdraws; an act of an agent is refused with `evidence` until change 9 of plan 8 | Their agent accepts an invitation, or leaves a space |
| 3. Handlers call the space | 1, 2, change 4a of plan 5. For another space, change 2 of plan 9; for another server, its change 7 | +1,000, −400 | The result verbs of `loom`, `profile` and `fabrichat/main` | With the place as a parameter: Ana invites Ben with one press, and Ben reads the space; in one space the roster row is in the same commit; Mallory presses the same button and nothing changes; a handler that gives another role than shown is refused with its roster row; a handler writes to a room and leaves it | "Invite", "Remove" and "Leave" are one press |
| 4. The sidebar shows Home | 3, change 2 of plan 9, changes 1 and 3 of plan 12 | +1,000, −3,000 | `members.ts`, `leave.ts`, `membership.ts`, the lists in `panels.ts`, and in `space-act.ts` and `cf-space-act` every act except creating. `directory.ts` keeps `spaces`, `recordSpace` and `personas`, as an interface that Home satisfies | Those of `row-members.test.ts` and `row-shell-directory.ts` as pattern tests in `patterns/system/home/`. In the browser, also 390 pixels wide: another pattern than Home accepts an invitation; Home's server stops, the last list appears and opens a space, and "Try again" works; another person on the same browser does not see it; a link from before the change works | One list instead of two, and people with names |
| 5. `sender` ends | Changes 1 and 2 of plan 2, change 1 of plan 5, change 1 of plan 13, change 5a of plan 11; not 1 to 4 | +450, −900 | `space_instance/sender.rs` except the queue's shares, `project_sender`, `Role::Sender`. The settings `sender_role` and `invitation_by_secret` go with change 5 of plan 11 | T-SHARE-9 and T-SHARE-10 without an entry in the members: Ana reads Mallory's offer; Mallory gets the outcome of sending it, and then the answer of a missing space for the page, for a count, for Ben's offer and for their own; a stranger's `join` in Loom gets "not found"; a verb without the declaration answers as if the space did not exist; all of this also through a call from another space, and in a session with limits | An invitation by name arrives |
| 6. An answer to an offer | 5, change 2 of plan 9, change 8 of plan 3. If a handler sends the offer to another space, change 4 of plan 9; for another server, its change 7 | +200, only in patterns | nothing | `patterns/system/home/`, with the place as a parameter: Ana declines, and Mallory reads that in their own Home and still nothing in Ana's; "Dismiss" sends nothing; Ben answers an offer that went to Ana, and Mallory's list does not change; an offer without a place can be declined; an offer that names an instance which Mallory cannot read is refused with "not found" | They learn that their offer was declined |

1, 2 and 5 do not need each other.

1. **Draw.** `cf-access` in `runtime/ui`, `compiler/src/table.rs` and
   `verify/src/plan/sections.rs`. The shell gives the `people` option of
   labs#11033 a source: the viewer's own names, and the profiles that prove
   their person.
2. **Check.** `Review` in `protocol/src/interaction.rs` carries the acts of the
   pressed control, and `signed_slice` compares them with the server's own view.
   `Authority::Space` keeps its name and carries a `SignedAct` in place of the
   digest; the shell's dialogs and `cf` sign it. `invoke_in`, `set_member` and
   `invite` (`store/src/space.rs`) take a permitted act. `leave`, `withdraw`,
   `redeem` and `recover` take none, and lose their test for an agent. Change 3
   of plan 8 follows, and removes the other tests of the kind of session.
3. **Call.** `space()` in the compiler, and the space as a participant in
   `prepare` (`application/event.rs`) and in `application/event/calls.rs`. A
   call to another server carries the signed act. A commit that changes members
   also writes the restore journal, as `receipts.rs` does for `guarded` verbs.
   The view `changes` names the pattern that sent the act. Convert `loom`,
   `profile` and `fabrichat/main`. A control in an embedded pattern needs change
   1 of plan 12.
4. **Sidebar.** Home's page gets "Accept", "Dismiss" and "Leave". "People" is a
   pattern in `patterns/system/`. It takes a reference to a space, reads
   `members(ref)` and offers `cf-access` controls. The pattern at the root of a
   space embeds it, or manages the members in its own way through `space()`.
   Home lists each space with a link to its root, and offers "People" for every
   space except itself. It does not ask what the root shows.
   - The shell mounts Home's page in the sidebar, on a phone in the same drawer
     as now. When Home is the open page, there is no sidebar.
   - If Home cannot load, the sidebar says why, with "Try again" above the last
     list that this browser received, as links with the time. The shell keeps
     that list in `localStorage`, one for each person.
   - `?panel=members` opens the root of the space on the screen. `join-link.ts`
     stays, so every link that was sent works, and its page draws the space, the
     role and the inviter with `cf-access`.
   - The shell keeps switching to a persona, because who signs is a matter of
     the session. Home may list the personas.
   - The shell still needs the list of spaces, `recordSpace` and `personas`. An
     interface `Directory` in `patterns/system/` states them for the compiler.
     The browser has no interfaces, so `directory.ts` compares the description
     of the root, which names each view and verb with its types, and accepts
     every root that has these. The harness finds `Asking` in the same way (plan
     7). Two relation IDs of Home that `directory.ts` contains (`runs`,
     `offers`) go: the verbs take the ID of the entry as a text. So another
     pattern than Home can be the root of a person's space.
   - Home compares its owner itself for what it shows (`viewer === state.owner`
     in `patterns/system/home/main.tsx`) and says "Home unavailable" to
     everybody else. These comparisons go. The declarations of its fields decide
     who reads what. Whoever may read nothing sees "Not shown to you" in each
     place, and whoever may read one list sees that list. `requireOwner` in
     `model.ts` decides about the verbs, not about reading, and stays.
5. **Sender.** `AdmitsSender` becomes the declaration under [Target](#target) in
   `compiler/src/types/annotations.rs`, and the plan's `owner_handlers` and
   `sender_handlers` become one table. Home's `offer` declares `"anyone"`,
   Loom's `join` `"reader"`. `routing.rs` admits a person without a role for
   `redeem`, an invitation's preview, and an event to a verb that declares
   `"anyone"`. `resolve` gives that person these verbs of the instance and no
   view. They get the outcome of their own event. Everything else keeps the
   answer of a missing space, in equal bytes, also a subscription and the
   address of a row that names them. So the read path tests a role in one place,
   where it computes the access of the session
   ([plan 16](16-groups.md#who-gets-an-answer)). A call from another space to
   such a verb is admitted in the same way, in `receive_call`
   (`application/event/calls.rs`). For a session with limits, it asks today
   whether the caller can read the instance. For such a verb it no longer does.
   Remove the `is_home` tests in
   `SpaceInstance::check`, `shared`, `invitation`, `issue`, `preview` and
   `redeem_digest`
   (`exec/src/space_instance/verbs.rs` and `invitations.rs`). An owner who adds
   a reader to a Home all the same shows them every row that was stored before
   change 1 of plan 13. The invitation says so, as every invitation does.
6. **Answer.** This is a convention of the patterns, and the runtime has no case
   for it. An offer gets an optional field `answers`, a reference to an instance
   that its sender can read, normally the sender's Home. The interface
   `OfferAnswers` in `patterns/system/` has one verb, `answer({ id, result, note
   })`. Home declares it `"anyone"`, because Ana has no role in Mallory's Home.
   - "Decline" in Ana's Home names the row of the offer. The handler marks it,
     reads `answers` from it and calls the verb, and the call runs as Ana. A
     call through a stored reference does not ask whether the caller can read
     the instance, and today a person with the role `sender` there can make one.
     Only a reference in the argument of an event is resolved for whoever sends
     it (CALL-4), so the control does not pass `answers`.
   - Mallory's handler looks for an offer with this `id` that went to the person
     who answers, and drops every other answer.
   - "Declined" tells Mallory something that only Ana knows. So it is a release
     and needs the press (change 8 of plan 3) or other evidence that statement 9
     of the guide accepts. "Dismiss" sends nothing.
   - Mallory can name only an instance that Mallory can read, because Mallory's
     event carries the reference. Otherwise the server already refuses the event
     with "not found". The reference gives nobody access: Ana cannot read the
     place through it, and Mallory still cannot read Ana's Home.
   - An invitation that Ana accepts needs no answer. Mallory sees in the shared
     space that Ana is there.

## Stored data and running clients

- Links and invitations keep working.
- Entries `sender`: dropped when the space opens. A stored plan with
  `sender_handlers` is read as `"reader"`, so no old verb opens to strangers. A
  space that has such an entry stops receiving from strangers until its pattern
  declares the verb `"anyone"`. No code adds the entry, so an owner added it by
  hand. List these spaces and update their patterns before this change is
  deployed. From then on, they receive from everybody.
- Joins and leaves that Homes record as unfinished: 4 lands when none are left
  on the deployments that exist.
- Pages from before 2 have to reload before they can change members.

## Cost

- One lookup of the role and one signature check for each act.

- Every page also opens Home, where the shell now reads several of its views: on
  a phone when the drawer opens, elsewhere after the page is drawn. Measure both
  with 200 spaces, and "People" with 200 members.

## Risks

| What could go wrong | What prevents it, or shows it |
| --- | --- |
| A pattern hides the act, or covers it | CLIENT-65, for every press. The words on the button stay the pattern's |
| A pattern swaps the person just before the press | The press counts for the new person, whom `cf-access` shows. Change 10 of plan 3 would stop it |
| Mallory names a profile "Ben" | The face shows that the viewer does not know this person. The finder lists people whom the viewer knows first |
| A pattern gives access that was not shown | `permits` compares each change with the acts shown, at commit |
| A page makes a person join a space to which they were invited by name | Allowed. The person can leave |
| A program that has the session's key signs an act that nobody saw | The server cannot tell. After 4 the browser signs `Authority::Space` only to create a space or a persona, and a test of the bundle checks that |
| An agent is talked into an invitation by a text that it read | A known gap for connected agents. Plan 8 says what limits it and what ends it |
| Two owners remove each other | One stays. The check for the last owner is unchanged |
| An open verb fills a Home | The limits on number, size and rate |
| An offer names an instance of somebody else as the place for the answer | The call reaches only a verb with the shape of `answer`, with Ana's own role there, and carries only the answer. The pattern that receives it compares the `id` and the person |
| A restore brings a removed member back | Change 3 writes the journal. `d52_restore_journal.rs` gets an event of a pattern |

## Specification

- Module 21: SPACE-10 loses `sender`, and SPACE-13 its rule for a Home. SPACE-17
  and 18 say "a press that showed the act, or a statement of the person's
  agent". SPACE-19: `leave` needs neither, whoever sends it. SPACE-21 allows a
  handler to change members through `space()`. SPACE-25 describes `SignedAct`.
  An owner's follows move from the evidence to "People".
- Module 23: SHARE-14 to 18, 22 and 24 (one event instead of a run, except for
  creating a space), T-SHARE-7, 9, 10 and 14.
- CLIENT-93 describes `cf-access`. LANG-125: `space()` in a handler, and who may
  send to a verb. LIFE-24: a recovery needs the role alone.
- CFC §3.6.3 has the rule. Two additions. (1) "`AddMemberIntent` comes from a
  press on a control that displayed the person, the role and the space. It
  covers one change of that space, with access to what is already there.
  Removing a member and deleting have an intent of the same form. An agent's
  statement gives the same intent (pull request F)." (2) "An event may be
  admitted from a principal without a role, if the receiving code declares it.
  What it writes has the readers that the field declares. The principal gets the
  outcome of the event, and reads nothing in that space."
