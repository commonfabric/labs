# Chat extensions: a conformance workload

Module 16 of [the runtime](README.md). It specifies one
workload in full: a chat that displays messages and runs reactions of kinds
its source does not name, the patterns that extend it, the steps of each
scenario, and what a run must observe or count for the scenario to pass.
Review it with knowledge of pattern authoring and of what a host pattern
may know about the patterns it holds.

## Scope

The workload tests three things together, on one pattern:

1. **Open kinds.** A host pattern displays and runs items of kinds that
   were not named when the host was written or compiled.
2. **Pattern references as values.** A pattern holds a reference to another
   pattern, binds some of its inputs, passes the reference to another
   pattern, and has that pattern supply the remaining inputs and
   instantiate it, once or many times.
3. **Shared text across kinds.** A message kind whose body is a text that
   several people edit at once, comments and reactions anchored to words
   of it, and what a viewer who may not read it learns.

Filled with many messages of many kinds, the same pattern is also a
workload for the engine's work and its labels: the W scenarios count the
work to display a list of instances of different patterns, and check how
labels behave across those instances.

This module states no requirement of its own. Each scenario exercises
requirements of other modules, which
[What each scenario exercises](#what-each-scenario-exercises) lists, and a
condition that fails is a finding against the requirement it cites or
against its implementation. The spellings `PatternRef<Input, Output>`,
`kind.bind(inputs)`, `RequiresIntegrity<T, R>`, `Text`, `Anchor`, and
`TextRange` are the placeholders of
[the pattern language](02-pattern-language.md). A field that may hold no
value holds `undefined`, and no type in this module includes `null`
(LANG-96).

[The mixed list](01-targets-and-measurement.md#workloads) measures the
latency of a collection of many kinds with generated member plans. This
workload has ten kinds written by hand, with their own rules, and passes
or fails on counts and observations and never on a time.

## Two kinds of reference

The chat receives two different kinds of reference, and the test depends on
keeping them apart.

- An **instance reference** names one running instance. Posting a poll to the
  chat passes an instance reference. The chat displays that instance; it does
  not create a new one, and every place that displays it shows the same state.
- A **pattern reference** names a pattern, with zero or more of its inputs
  already bound. Its type is `PatternRef<Input, Output>`: a pattern that
  still needs `Input` and exports at least `Output`. Installing a reaction
  kind passes a pattern reference. The chat stores it, and each time a
  participant chooses that kind on a message, the chat instantiates it with
  the remaining inputs.

A pattern reference with some inputs bound is a **curried** pattern
reference, made by `kind.bind(inputs)`. Binding creates no instance. An
input that is bound cannot be bound again: binding it is refused, by the
type checker where it can see the binding and at run time otherwise. Two
pattern references are equal when they name the same pattern and bind the
same inputs to equal values.

**Instantiating** a pattern reference creates a new owner of the pattern's
state, with its own identity: either a new instance, or a new row of the
host to which the pattern is applied as a sub-pattern of that row. A runtime
may offer either form, and the scenarios pass with either. This document
calls the result a **reaction instance** in both cases.

## Patterns

Every pattern below is compiled on its own. Only the chat is compiled before
the scenarios start; the others are compiled, or at least first loaded, after
the chats are running.

**Chat** is the host. Its source imports none of the other patterns and
contains no list, switch, or table of the kinds it can display. It holds:

- `messages`: an ordered list. Each message has its own identity, the poster,
  and `body`, an instance reference to any instance that satisfies the
  message interface below.
- `installed`: the reaction kinds offered in this chat's picker. Each entry
  has a display name and `kind`, a pattern reference typed
  `PatternRef<ReactionInput, Reaction>` by the reaction interface below.
- `reactions`: the reaction instances that are open as drafts or published.
  Each has the issuer, `message` (the message it is about), `kind` (the
  pattern reference it was instantiated from), whether it is published, and
  the reaction instance itself.

The chat exports three operations:

- `post(body)` appends a message whose body is the given instance reference.
  It creates no instance.
- `install(name, kind)` adds an entry to `installed`. If an equal pattern
  reference is already installed, it changes nothing. It creates no instance.
- `adopt(reaction, destination)` passes the reaction's `kind` and display
  name to the destination chat's `install`, acting as the participant who
  chose to adopt.

An operation on one message or one reaction is given that row. A row has no
identifier field: the row itself, passed as a reference, names it, and an
operation given a row reads and writes that row and no other member of the
list.

For each message, the chat displays the body's own view, a picker with one
choice per installed kind, and the reactions about that message, each shown
with its instance's own view and an information control (ⓘ) that names the
kind and offers adoption into another chat. Choosing a kind in the picker
instantiates that kind's pattern reference with the arguments the reaction
interface below lists, and displays the new reaction instance's view as a
draft under the message, in the session that chose it. Other participants
see only published reactions. Canceling the draft discards the reaction
instance and publishes nothing.

**The message interface** is what the chat can rely on in a body:

- `summary`, a string to show when the body has no view of its own;
- `activity`, a number that increases each time the body changes, used to
  sort messages by recent activity;
- optionally `pinned`, a writable boolean the body owns, which the chat's
  "Pin" control writes through;
- optionally `text`, a shared text the body lets others read and anchor
  to, but not write. The chat itself never reads it.

A body may also have its own view and its own operations. When a body has a
view, the chat displays it; otherwise it displays `summary`. When the viewer
may not read a body, the chat displays "Unavailable", the same for every
kind, and nothing taken from the body. A body kind
decides how it provides each field: it may store it, compute it, or take it
from another instance.

**The reaction interface** is the signature the chat instantiates a kind with.
The chat supplies two arguments:

- `message`: a reference to the message the reaction is about.
- `publish`: an operation that publishes this reaction instance as a
  reaction about `message`, issued by the participant who opened it. The
  chat creates a new `publish` for each instantiation; it cannot publish to
  another message or as another participant, and it works once.

The reaction instance provides a view, which serves as the draft editor
before publishing and as the reaction's display after.

**Text** is a message kind that stores `summary` and `activity` and has no view.
**Poll** is a message kind with choices, a ballot per voter, a view with vote
buttons and tallies, and its own read and vote rules: a participant who may not
vote gets no vote buttons, and a vote from that participant is refused by the
poll. **Planner** is a pattern that creates a poll, displays it in its own view,
and posts the poll's instance reference to a chat. **Task** is a message kind
with a title, a done flag, and a "Mark done" button.

**Offer help** is a reaction kind with three arguments: `team`, a reference to
a group of people, and the two the chat supplies. Its state is the offer text
and who accepted it. Before publishing, its view is a text field and an
"Offer" button. After publishing, it displays "*issuer* offers to *text*",
names the team, and shows an "Accept" button to members of `team` until
someone accepts; then it shows who accepted.

**Co-sign** is a reaction kind with only the two arguments the chat supplies.
Its state is a list of signers, starting with the participant who published
it. Its view shows the signers and a "Sign" button.

**Note** is a message kind whose state is `text`, a shared text, and
`comments`, rows that each hold an author, words, and `range`, a span of
`text`. `summary` is the text's first line, and `activity` is the text's
version (DATA-81), which grows by one with each committed edit. Note exports
`text` through the message interface. Its view is a shared editor bound to
`text`, which shows the carets of the others editing it, a highlight over each
comment's range, a "Comment" control that comments on the current selection,
and a "Stamp" verb that inserts a dated line at the start of the text.

**Quote** is a reaction kind with only the two arguments the chat supplies. Its
draft view has a field for words. Its "Quote" button finds the first occurrence
of those words in the message body's `text`, stores a range over them, stated
against the text its handler read (DATA-85), and publishes. A published Quote
shows the words its range covers now. A body that exports no `text` cannot be
quoted, and the button then writes nothing.

**Installer** is a pattern that names Offer help and holds a reference to a
team. It calls a chat's `install` with `OfferHelp.bind({ team })` and the
display name "Offer help".

The following sketch shows the chat's data and operations. It is not in any
particular language.

```text
Chat
  messages:  Message[]    Message   { poster, body: instance ref }
  installed: Installed[]  Installed { name,
                                      kind: PatternRef<ReactionInput,
                                                       Reaction> }
  reactions: Reaction[]   Reaction  { issuer, message, kind, published,
                                      reaction instance }

  post(body)              messages.push({ poster: actor, body })
  install(name, kind)     if no entry has kind === this kind:
                            installed.push({ name, kind })
  open(message, entry)    instantiate entry.kind with { message,
                            publish: publishOnce(message, actor) }
  cancel(reaction)        remove reaction and its reaction instance
  adopt(reaction, dest)   dest.install(nameOf(reaction.kind), reaction.kind)
```

## Setup

There are four people: Ada, Bea, Cy, and Dan. There are two chat instances,
**Lunch** and **Garden**, in one space. Ada, Bea, and Cy are participants of
both, and Dan is a participant of Garden only, so Dan may not read what is
in Lunch. Ada may install kinds in Lunch. Bea may install kinds in Garden.
Cy and Dan may install in neither. The "Helpers" team has Bea and Cy as
members and is readable by all four. The ⓘ control's confirmation is a
surface on which the runtime can verify that a person made the gesture.

Before any scenario, compile Chat, create Lunch and Garden, open both in
sessions for Ada, Bea, and Cy, and open Garden in a session for Dan. Record
the chat's compiled plan identity. Both pickers and both message lists
start empty. No other pattern of this document has been loaded.

## Recording a run

A test cannot rely on what views look like: two instances with identical
views can hide a shared instance, and a copy can look the same as the
original. A run therefore records an identity at each point where an instance
is created, and checks identities and instance counts, not only visible text.

Two rules this workload uses are behind settings that are off unless a
deployment turns them on
([Labels and policy](08-labels-and-policy.md#settings-for-proposed-relaxations)).
R4's check for Dan needs `release_by_gesture`, and the announcement line in
W5 and W6 needs `skip_for_integrity`. The suite runs twice, with both off
and with both on. With a setting off, the conditions that name it are
replaced by the ones stated beside them for that case, and a run records
which settings were on.

For each run, record:

- the runtime and language revision;
- the chat's plan identity before the first scenario and after the last; the
  two must be equal;
- that each extension pattern was compiled separately from the chat;
- that every step went through the patterns' exported operations or their
  views' controls, not through direct writes to stored state;
- for each pass condition, whether the run checked it or it was inferred;
- for the W scenarios, the counts W0 lists, per read;
- for the S scenarios, the rows and bytes written per committed edit;
- the settings that were on;
- each operation supplied by a mock or by a proposed language addition.

## Scenarios: open kinds

### K1. Post one instance twice

Ada's planner creates a poll with the choices Soup and Salad that Ada, Bea,
and Cy may read and Ada and Bea may vote in. Ada votes Soup through the
planner. The planner posts the poll to Lunch twice. Bea posts a text message,
"Lunch on Friday", to Lunch through the same `post` operation.

Bea votes Salad through the first message's view.

Pass when:

- Lunch has three messages with three distinct message identities.
- Both poll messages hold the same instance reference, which is the
  planner's poll. No poll instance was created by posting.
- Both poll messages have Ada as their poster: the planner's posts act as
  the person whose action made the planner post.
- Before Bea's vote, both poll messages show Soup 1. After it, both poll
  messages and the planner's own view show Soup 1 and Salad 1.
- The text message shows "Lunch on Friday". The list holds two kinds.

### K2. A message kind compiled after the chat is running

With Lunch open in Bea's and Cy's sessions, compile Task, create a task "Book
a table", and post it to Lunch. Do not reload either session.

Cy presses "Mark done" on the task.

Pass when:

- Both open sessions show the task with its own view and its "Mark done"
  button, without a reload.
- After Cy's press, both sessions show the task as done.
- The two poll messages are unchanged. The list holds three kinds.
- The chat's plan identity is unchanged.

### K3. Each instance keeps its own state

Post a second task, "Bring napkins", to Lunch.

Pass when the second task shows as not done while the first shows as done.
Combined with K1, this shows that state belongs to the instance: two messages
with one instance share state, and two instances of one kind do not.

### K4. A body keeps its own rules

Ada's planner creates a second poll that only Ada may read and vote in, and
posts it to Lunch.

Pass when:

- Cy's session shows "Unavailable" for that message, with no tallies and no
  vote buttons.
- Cy's view of the first poll shows its tallies and no vote buttons, and a
  vote Cy sends through that message is refused by the poll.
- Nothing in Cy's session shows a tally or choice of the private poll,
  including the chat's own display of the message.

## Scenarios: pattern references

### R1. Install a curried reference

The installer binds `team` to Helpers and calls Lunch's `install`. It then
calls `install` again with an equal reference. An independent caller installs
Co-sign in Lunch.

Pass when:

- Ada's and Bea's open Lunch sessions show two choices, "Offer help" and
  "Co-sign", without a reload.
- Offer help appears once, after two installs.
- No Offer help or Co-sign reaction instance exists.
- Garden's picker is still empty.
- The chat's plan identity is unchanged.

Installing Offer help bound to a different team adds a second entry, since
the two references are not equal. A run may check this with a second team;
it is not needed for the scenarios that follow.

A pattern that binds `team` again on the installed reference is refused, and
the installed entry still binds Helpers.

### R2. Instantiate the same reference twice

In one session, Ada chooses Offer help on the first poll message and types
"bring plates". In a second session, Ada chooses Offer help on the second
poll message and types "carry boxes". Ada cancels the second draft and
presses "Offer" on the first. Ada then chooses Offer help on the first poll
message again, and cancels.

Pass when:

- Each choice created a new Offer help reaction instance. The three have
  distinct identities.
- While both drafts are open, each holds its own text, and Bea and Cy see no
  reaction on either message.
- The first reaction instance received `team` bound to Helpers, the first poll
  message, and its own `publish`. The second received the same `team`, the
  second poll message, and a different `publish`.
- After cancel and Offer, exactly one reaction exists: "Ada offers to bring
  plates", about the first poll message, issued by Ada, with kind equal to
  the installed reference. The second poll message has no reaction, and both
  still show the same poll.
- The third reaction instance opened with an empty text field.
- Calling the first reaction instance's `publish` a second time adds no
  reaction.

### R3. Use a published reaction

Ada, who is not a member of Helpers, views her offer. Cy, a member, presses
"Accept" on it. Bea chooses Co-sign on the first poll message and publishes
it. Cy presses "Sign" on it.

Pass when:

- Before Cy accepts, Bea and Cy see an "Accept" button on the offer and Ada
  does not, because the bound `team` decides who may accept.
- After Cy accepts, Ada and Bea see the offer as accepted by Cy.
- The first poll message shows two reactions of two kinds. The Co-sign
  reaction lists Bea and Cy.
- Accepting, signing, and viewing created no reaction instance and did not
  change either picker.
- The chat contains no code for "Accept" or "Sign".

### R4. Pass a reference through a second pattern

Bea opens the ⓘ control beside Ada's offer. It names Offer help. Bea closes
it, opens it again, chooses Garden, and confirms. Bea then confirms a second
time.

In Garden, Bea posts a text message "Planting day", chooses Offer help on
it, types "bring seeds", and presses "Offer".

The reference Bea adopts was curried by the installer, stored by Lunch,
passed by Lunch to Garden, and stored by Garden before it is instantiated.

Pass when:

- Opening and closing ⓘ changed nothing.
- After the two confirmations, Garden's picker shows Offer help once and not
  Co-sign. Garden's entry equals Lunch's entry: the same pattern, with `team`
  bound to Helpers.
- Adoption created no reaction instance and added no message or reaction to
  Garden.
- The new Garden reaction instance has a new identity, an empty draft before Bea
  types, the Garden message as its target, and Helpers as its team. Its
  published reaction shows "Bea offers to bring seeds" with an "Accept"
  button for Helpers members, and nothing from Ada's offer.
- Ada's offer is still in Lunch, about the same message, still accepted by
  Cy.
- With `release_by_gesture` on, Dan, who may not read Lunch, sees Offer
  help in Garden's picker and Bea's Garden offer, without an "Accept"
  button. Bea's confirmation is what lets the entry, found in Lunch, carry
  Garden's readers rather than Lunch's. Helpers, bound in the entry, keeps
  its own readers.
- With it off, Garden's entry keeps the label of Lunch, where it was
  found: Dan does not see Offer help in the picker, and Bea's Garden offer
  is withheld from Dan.

A run may also check that an adoption no person confirmed, such as one a
pattern makes on its own, stores an entry that Dan cannot read and does not
see in the picker.

### R5. A passed reference carries no install rights

Cy opens ⓘ beside Ada's offer in Lunch, chooses Garden, and confirms.

Pass when Garden refuses the install, Garden's picker is unchanged, no
reaction instance was created, and Cy's session reports that the adoption
was refused. Nothing Cy's adoption did in Lunch is kept. Holding a pattern
reference lets a pattern instantiate it or pass it on; it does not let the
holder install into a chat whose rules refuse that holder.

## Scenarios: shared text

The S scenarios run in Lunch after R5. Note and Quote are compiled after the
chat is running, and the chat's plan identity is checked again at the end.

### S1. A shared text as a message body

Ada creates a Note whose text is "Picnic on Sunday", followed by a few lines,
and posts it to Lunch. Ada and Bea then type into it at once: first both at
the end of the first line, then on different lines. Bea's connection is
delayed by a varying amount throughout.

Pass when:

- The Note appears in every open Lunch session through its own editor,
  without a reload, and the chat's plan identity is unchanged.
- Each keystroke appears in the typist's own editor at once, without
  waiting for the server.
- Ada's and Bea's editors end with the same text, which holds every
  keystroke of both. Text the two typed at one offset appears in the order
  the server committed it. Neither caret jumps.
- Each sees the other's caret while both type. After both close the Note,
  no stored row holds a caret or a selection.
- The chat's search finds the Note by a word typed into its first line, and
  its `activity` has grown by the number of committed edits.
- Several edits committed in one batch write the text once.

### S2. A comment stays on its words

Bea selects "bring a blanket" in the Note and adds the comment "I have two".
While Bea selects, an edit of Ada's is still on its way to the server. Ada
then types before the words, directly at their start, inside them, and
directly after their end. Ada then deletes "a blanket".

Pass when:

- The comment covers the words Bea selected, although Ada's edit arrived
  between the selection and the comment.
- In both editors the highlight stays on the words through every edit: text
  typed before them moves it, text typed at their start or inside them is
  covered, and text typed directly after their end is not.
- After the deletion the comment remains, with an empty range where the
  deletion began.
- No handler of the Note or of the chat ran to move the comment.

### S3. A reaction anchored to a body the chat does not name

Ada installs Quote in Lunch. Bea chooses Quote on the Note's message, types
"bring plates", and presses "Quote". Ada then types before the quoted words
and inside them. Bea chooses Quote on a Text message, types a word that
message holds, and presses "Quote".

Pass when:

- The published Quote shows "bring plates", and after Ada's edits shows the
  words its range covers now, in every session, with no handler run.
- The Quote's range is stored in the Quote's own state and names the Note's
  text. Nothing was written to the Note.
- The Quote on the Text message was not published, and nothing was
  written.
- Neither the chat's source nor its plan names Note, Quote, or a text
  field, and the chat's plan identity is unchanged.

### S4. An edit by a handler while people type

While Ada and Bea type in the Note, Cy presses "Stamp", which inserts a
dated line at the start of the text. A run may also have the verb sent by
a pattern acting for Cy, such as an agent; the conditions are the same.

Pass when:

- Ada's and Bea's editors end with the same text, which holds every
  keystroke of both and the stamp at the start.
- Bea's comment and the Quote still cover their words, and both carets
  moved down with the text they were in.
- Neither editor became read-only or dropped an edit it had not yet had
  confirmed.
- The record of edits attributes the stamp to Cy and each keystroke to the
  person who typed it.

### S5. A shared text a viewer may not read

Ada creates a second Note, "Gift for Cy", whose state only Ada and Bea may
read, and posts it to Lunch. Ada and Bea type in it at once. Bea comments on
a selection in it, and publishes a Quote of words in it.

Pass when, for Cy:

- Cy's item for the message shows "Unavailable", with no editor, text, or
  `summary`.
- Cy's session receives no caret, selection, or record of who is present in
  that Note.
- Cy sees neither the comment, nor the words or the offsets of the Quote's
  range.
- Cy's observations, including the messages Cy's session receives and the
  counts of W0, are the same in a second run in which the Note holds other
  text and Ada and Bea make other edits at other offsets.

And for Ada and Bea, S1 and S2 hold in the second Note as in the first.

## Scenarios: the polymorphism workload

The W scenarios use only message kinds, which a runtime can run without
pattern references. They count work at two sizes and check labels across
kinds. A count is of work, never of time: a W scenario passes or fails on the
counts and observations it lists.

### What the chat displays for the workload

The chat is compiled once, before any scenario, with everything below. None
of it names a kind.

- **The message list** shows `messages` in their stored order, in a window
  of 50 messages that the viewer scrolls. Each item is a row of the chat's
  own per-message sub-pattern, which mounts the body's view or its `summary`
  and adds the chat's own controls.
- **Per-message state.** Each item has `expanded`, a per-session flag, and
  `hidden`, a per-user flag. `hidden` carries a policy that only its user may
  read it. "Hide" is one verb of the chat, and each item's control passes it
  that item's row.
- **"Pin"** on an item writes `true` through the body's `pinned` reference,
  when the body has one.
- **The active list** shows the 50 messages with the highest `activity`, in
  a second window. It asks for no `skip`.
- **The search** lists those of the latest 20 messages whose `summary`
  contains a word the viewer types. A member's `summary` decides whether
  the member appears, so the search is a listing over that field of every
  one of the 20, and a strict read of it fails when one of them is withheld.
  The search asks for `skip`.
- **The weekly count** is the number of the latest 20 messages whose
  `activity` falls in the last seven days, an aggregate over that field.
- **The announcement line** shows the latest of the latest 20 messages,
  reading `summary` as `RequiresIntegrity<string, ModeratorAuthored>`, where
  `ModeratorAuthored` is the integrity "authored by a moderator of this
  chat". It asks for `skip`, so a message whose `summary` lacks that
  integrity is withheld from the line as a value the viewer may not read is.
  Ada is Lunch's only moderator.
- **"Feature"** is one verb of the chat, and each item's control passes it
  that item's row. Its event requires `ModeratorAuthored` of the message's
  `summary`, by type, and it sets a `featured` flag on the item.

### Message kinds of the workload

Ten kinds, each compiled separately from the chat and from each other. Each
kind's relation permits `skip` for listings and not for aggregates, except
Restricted poll's, which permits neither. No kind's `summary` or `activity`
depends on who reads it.

- **Text.** `summary` is stored. Readable by the chat's participants.
- **Poll.** `summary` is computed from the tallies, as "Soup leads, 3 to 1".
  Readable by participants.
- **Task.** `summary` is the stored title, readable by participants. A
  nested record `details` holds `due`, readable by participants, which may
  hold no value, and `note`, readable only by the assignee.
- **Link.** `summary` is bound to the title output of a Document instance,
  and carries the Document's labels.
- **Secret.** `summary` is computed from a confidential text, and it and
  `activity` are readable only by sender and recipient. That a Secret
  exists is readable by participants.
- **Restricted poll.** `summary` is computed from the tallies, and it and
  `activity` are readable only by named readers. That it exists is readable
  by participants.
- **Announcement.** `summary` is stored, with the integrity "authored by a
  moderator of this chat". Readable by participants.
- **Image.** `summary` is the stored caption. Readable by participants.
- **Checklist.** `summary` is computed, as "3 of 5 done", from per-item
  state that all participants share. Readable by participants.
- **Whisper.** `summary` is stored. The row and its existence are readable
  only by sender and recipient. The sender's pattern creates a Whisper and
  posts it to the chat in one event.

Restricted poll is a separate kind from Poll, with its own plan. Task and
Poll export `pinned`. Task's `pinned` accepts a write from any participant.
Poll's `pinned` accepts a write only with the integrity of the poll's
creator.

An eleventh kind, **Sticker**, has a stored `summary` and a view of its own.
It is compiled during W6.

### W0. The data set

Two runs, identical except for size:

- Lunch holds 1,000 messages in one run and 10,000 in the other, 100 or
  1,000 of each of the ten kinds, interleaved so that every window of 50
  holds all ten kinds.
- The latest 50 messages, and the latest 20, are the same instances in both
  runs, with the same state, and the latest 20 include at least one
  Secret, one Restricted poll, and one Whisper. Every count below compares
  a window between the runs, so the two windows read the same members.
- One Text message's `summary` is redirected, by an override, to a field of
  a Document instance. It is among the latest 50.
- A tenth of the Tasks have no `details.due`.
- Ada, Bea, and Cy have Lunch open in a browser each. Cy is not a reader of
  the Restricted polls, sends and receives no Secret or Whisper, and is the
  assignee of no Task. Ada is the assignee of every Task, a reader of every
  Restricted poll, and the sender or recipient of every Secret and Whisper.

A run records the counts a runtime keeps per read: plan evaluations, rows
read, rows sent, plans sent, lookups through bindings, and rebuilds of
maintained views. A run that cannot report a count states that the count is
missing; it does not substitute a time.

### W1. One evaluation per kind

Each viewer opens Lunch. Then Bea votes in a Poll in the window. Then a
fourth session, opened by Bea, opens Lunch.

Pass when, at both sizes:

- The first read of the window runs one evaluation per distinct kind among
  its members, ten, besides the chat's own, and not one per member.
- Rows read and rows sent for the first read are equal at 1,000 and at
  10,000 messages.
- After Bea's vote, the reads that follow evaluate the Poll kind's plan only,
  and read no row of another kind's relations.
- Bea's second session reads no more rows than a repeated read of the window
  in her first session.

### W2. Fallback and order

Scroll each viewer's message list from the start to the end, and read each
viewer's active list.

Pass when:

- The message list shows the messages in their stored order, at both
  sizes: each kind that has a view through its view, and Text, which has
  none, through its `summary`.
- Ada's active list holds the 50 messages with the highest `activity`
  across all kinds, with ties in stored order. Rows read for it are equal
  at 1,000 and at 10,000 messages. W5 covers Cy's.
- A read of the active list that mounts no member's own view, such as one
  that shows only `summary`, loads and evaluates no member plan.
- After Bea's vote in W1 moves a Poll to the top, the commit of the vote
  runs the Poll kind's plan for that Poll alone, and the active list's next
  read reads no row of an unchanged kind outside the window.

### W3. One field, four sources

The window holds Text members, which store `summary`; Poll members, which
compute it; Link members, which have it bound to a Document's title; and the
one Text member whose `summary` is overridden.

Change the title of a Document that a Link in the window is bound to, and the
field the override points to.

Pass when:

- The chat's plan states `summary` once, as a field of the message
  interface. It declares nothing about which kind stores it, computes it, or
  takes it from elsewhere.
- Each member shows the current value from its own source, after each
  change.
- Reading the window does at most one lookup per Link member in the window,
  and none per Link member outside it.
- Reading the Text members that have no override reads no more rows than it
  did before the override was made. Making the override rebuilt the views
  over that column once.

### W4. State, verbs, and writes in one list

Ada expands three items of different kinds and hides one. Bea opens the
same window in two sessions and expands a different item in each. Cy marks a
Task done and votes in a Poll, both from inside their items. Bea presses
"Pin" on a Task and on a Poll that Ada created. Ada presses "Pin" on the same
Poll.

Pass when:

- Each `expanded` flag shows only in the session that set it, and each
  `hidden` flag only for its user. Bea cannot read Ada's `hidden` flags,
  because of the flag's policy and not because of its scope.
- Each flag stays with its item after a scroll that takes the item out of the
  window and back, and after a reorder of the active list.
- Each "Hide", "Mark done", and vote event names the handler and the row of
  its own item. No event reaches another item.
- A "Hide" reads and writes its own item's row and no other. Ada's "Hide"
  does not conflict with a concurrent "Hide" by Bea on another item. A
  "Hide" by Cy has the same outcome, label, and rows read in a second run
  that differs only in holding one more Whisper.
- Bea's pin on the Task is admitted. Bea's pin on the Poll is refused at
  commit, because the field requires the creator's integrity, and the refusal
  says the field stated the requirement. Ada's pin on the Poll is admitted.
- The chat's plan holds no case for Task or Poll; both writes go through the
  same `pinned` reference of the message interface.

### W5. Mixed labels in one list

Read the message list, the active list, the search for a word every
`summary` holds, the weekly count, the announcement line, and a list of
open Tasks sorted by `details.due`, which asks for no `skip`, as Ada and as
Cy. Then sort the Task list by `details.note` instead. Then post Text,
Secret, and Whisper messages until the latest 20 hold no Restricted poll,
and repeat Cy's reads.

Pass when:

- Cy's message list shows every member Cy may read with its own view. Each
  Secret and Restricted poll shows "Unavailable". Each Whisper is absent: the
  event that created it also posted it, so its place in the list carries the
  Whisper's existence label.
- Cy's search is refused while a Restricted poll is among the latest 20,
  because that kind's relation does not permit `skip`. Without one, Cy's
  search lists the other members and omits the Secrets, under their
  relation's permission for listings, and the Whispers, which Cy does not
  know exist. Cy is told nothing about how many were omitted; the audit log
  records the Secrets' omission.
- Cy's weekly count is refused while a Secret is among the members it
  counts, because the Secret relation does not permit `skip` for
  aggregates. Whispers do not cause the refusal.
- The chat cannot make the search skip Restricted polls. It can make the
  search strict for Secrets, and then Cy's search is refused.
- Cy's active list is refused at every step, because it orders every
  member by `activity`, which Cy may not read for the Secrets and the
  Restricted polls.
- With `skip_for_integrity` on: while a Restricted poll is among the
  latest 20, the announcement line is refused for Ada as well as for Cy.
  Ada may read the poll, so the refusal is for integrity alone: the poll's
  `summary` lacks `ModeratorAuthored`, and its kind permits no `skip`.
  Without one, the line shows the latest Announcement among the latest 20,
  or nothing if there is none.
- With it off, the announcement line is refused for every viewer whenever
  one of the latest 20 lacks `ModeratorAuthored`, and shows the latest
  message when all 20 carry it.
- Cy's Task list shows each Task's title and `details.due`, and no
  `details.note`. The Tasks with no `due` come last, both in an ascending
  and in a descending sort. Sorted by `details.note`, Cy's read is
  refused, because the note decided the order.
- `details.note` and `details.due` have separate field identifiers and
  labels. A handler that changes `details.due` leaves the label of
  `details.note` unchanged.
- Ada, who may read every member, gets results equal to those of running the
  chat as plain code over all rows.
- Cy's observations are the same in a second run in which every Secret,
  Restricted poll, Whisper, and `details.note` holds different content.

### W6. A kind added at size

During the 10,000-message run, after W5, with all three sessions open,
compile Sticker and post one Sticker at the end of the list. Post one
Announcement by Ada and one Text by Bea with the same words. Bea presses
"Feature" on Ada's Announcement and on her own Text.

Pass when:

- Each open session receives the Sticker plan once, with the change that
  adds the Sticker, and shows the Sticker through its own view without a
  reload.
- The next read of the window adds one evaluation, for Sticker, and does not
  evaluate the other kinds' plans again.
- Adding the Sticker checked Sticker's plan against the message interface
  once.
- The chat's plan identity is unchanged.
- With `skip_for_integrity` on, the announcement line shows Ada's
  Announcement for every viewer. Bea's Text, with the same words, is never
  shown there, and neither is the Sticker, though Sticker joined after the
  chat was compiled. With it off, the line is refused, and no viewer is
  shown Bea's Text or the Sticker there.
- Bea's "Feature" on the Announcement sets its `featured` flag. Bea's
  "Feature" on her Text is refused before the verb runs, and writes
  nothing.

## Results that indicate a wrong implementation

Some implementations pass the first screenshots and fail a specific
scenario:

- A chat that copies a body's state when posting fails K1: the two poll
  messages diverge after Bea's vote.
- A chat with a switch over known kinds, or one recompiled to add a kind,
  fails K2 or R1 on the plan identity check.
- A chat that stores one reaction instance per installed kind and reuses it
  fails R2: the two drafts share text or target.
- An install that stores an instance rather than a pattern reference fails R1
  (an instance exists after install) and R4 (Garden's offer shows Ada's text
  or acceptance).
- A chat that displays a body's data in its own view fails K4.
- An adopt that drops bound arguments fails R4: the Garden offer has no team.
- A list that evaluates each member on its own fails W1 on the evaluation
  count, and one that reads the whole collection to fill a window fails W1
  and W2 on rows read at 10,000.
- A runtime that treats a per-user scope as privacy fails W4 if `hidden` has
  no policy, and one that lets the reader choose `skip` fails W5.
- A fallback that shows a withheld body's `summary` fails W5.
- An event one pattern sends to another that acts as the sending pattern
  rather than as the person fails K1 on the poster and R5 on the refusal.
- An adoption that keeps the label of the chat the kind was found in fails
  R4 for Dan. One that drops it without a person's gesture fails R4's
  optional check.
- A verb that requires an integrity and checks it after running fails W6
  if it wrote anything for Bea's Text.
- A "Hide" that finds its item by a field value, such as a key the chat
  stores, fails W4: it reads that field of every item, so in the second run
  Cy's "Hide" reads one more row and carries the extra Whisper's label.
- An editor that sends the whole text with each change fails S1: one of two
  people typing at once loses keystrokes.
- A comment or a Quote that stores offsets as numbers, or the quoted words,
  fails S2 and S3: it drifts off its words, or shows words the text no
  longer holds.
- Carets relayed to every session fail S5. An anchor whose offset carries
  only its writer's label fails S5's second run: Cy learns where Ada typed.

## What each scenario exercises

| Scenario | Requirements | Tests of other modules that cover part of it |
| --- | --- | --- |
| K1 | LANG-9, LANG-62, LANG-85, LANG-93, DATA-1, DATA-14, DATA-17, DATA-56, CORE-102 | |
| K2 | DATA-69, LANG-85, PLAN-56, CLIENT-39, CLIENT-41 | T-DATA-12 |
| K3 | DATA-32 | |
| K4 | DATA-35, DATA-70, LABEL-33, VIEW-79, VIEW-81, VIEW-83, LANG-30, LANG-92 | |
| R1 | LANG-86, LANG-87, DATA-14, DATA-72, DATA-73, CORE-56 | T-DATA-22 |
| R2 | LANG-30, LANG-33, LANG-57, LANG-88, LANG-93, DATA-40, DATA-53, DATA-55, DATA-56, DATA-67, DATA-74, DATA-80, CORE-102, CORE-103 | T-DATA-22 |
| R3 | LANG-30, DATA-38, CLIENT-39, CLIENT-41 | T-CLIENT-8 |
| R4 | LANG-85, LANG-86, LANG-93, DATA-12, DATA-72, DATA-73, DATA-76, CORE-102, LABEL-76, LABEL-94, CLIENT-65, CLIENT-70, CLIENT-80 | T-LANG-19, T-DATA-22, T-LABEL-30 |
| R5 | LANG-30, LANG-40, DATA-75, CORE-102, LABEL-88 | |
| S1 | LANG-9, LANG-84, LANG-94, LANG-95, DATA-69, DATA-81, DATA-82, DATA-88, STORE-80, VIEW-77, CLIENT-41, CLIENT-81, CLIENT-82, CLIENT-85 | T-DATA-23, T-STORE-25, T-CLIENT-21 |
| S2 | LANG-94, DATA-84 to DATA-87, CLIENT-83, CLIENT-84 | T-DATA-23, T-CLIENT-21 |
| S3 | LANG-30, LANG-94, DATA-83 to DATA-88 | |
| S4 | DATA-82, DATA-83, DATA-84, CORE-102, LABEL-46, LABEL-95, CLIENT-81, CLIENT-85 | T-DATA-23 |
| S5 | CORE-57, LABEL-35, LABEL-54, LABEL-95, CLIENT-85 | |
| W1 | DATA-44, DATA-69, DATA-71, VIEW-35, VIEW-76 | T-DATA-12 |
| W2 | DATA-27, DATA-45, VIEW-2, VIEW-77, VIEW-78, VIEW-85, VIEW-86, CLIENT-41 | |
| W3 | DATA-46, DATA-48, DATA-49, DATA-69, VIEW-39, VIEW-76, VIEW-77 | |
| W4 | LANG-13, LANG-84, LANG-85, LANG-93, DATA-36, DATA-41, DATA-67, CORE-56, CORE-103, CORE-104, PLAN-89, LABEL-45, LABEL-46, LABEL-50, CLIENT-39 | T-DATA-21, T-CORE-17, T-LABEL-14 |
| W5 | LANG-2, LANG-91, LANG-96, DATA-68, DATA-69, DATA-70, CORE-91, STORE-81, VIEW-77, VIEW-82, LABEL-35, LABEL-36, LABEL-38, LABEL-40, LABEL-90, LABEL-91, LABEL-92 | T-LANG-2, T-LABEL-13 |
| W6 | LANG-93, DATA-44, DATA-69, PLAN-56, VIEW-84, LABEL-47, LABEL-89, LABEL-92, LABEL-93, CLIENT-41 | T-LABEL-29 |

Four rows of [Rulings needed](08-labels-and-policy.md#rulings-needed) that
have no ruling decide conditions of this workload, and each is built as
proposed: the acting principal of a sent event (K1, R4, R5, S4), an
integrity a reader requires (W5, W6), a pattern chosen by a labeled value
and its release by a gesture (R4), and the labels of a text field's
version, its anchors, and presence in it (S5). A ruling that differs
changes the conditions here in the same change.

## What the workload does not cover

It runs in one space, the home of every pattern reference it uses. It does
not exercise:

- a pattern reference stored in or passed to another space, and a per-row
  application that is unavailable while the home cannot be reached
  (DATA-72, VIEW-79);
- a reference whose hash names another version than the space holds, or an
  upgrade that changes an input a stored reference binds (DATA-78);
- a bound reference to a row that is later removed (DATA-15);
- the reasons pending, syncing, error, and obsolete (VIEW-79), an interface
  field marked as having no value (VIEW-85), and an interface field that
  depends on the viewer (VIEW-86);
- a reference to a row whose existence is confidential, stored in a later
  event than the one that created it. W5 creates and posts each Whisper in
  one event;
- an edit against a version older than the store keeps (STORE-79), an
  anchor whose text field's row was removed (DATA-86), a text with
  thousands of anchors, and shared values other than one string;
- `null` in data from outside (LANG-97), since no kind decodes a response.

The tests of the modules those requirements belong to cover them.

## Where it runs

| Run | What it has | Scenarios | Milestone |
| --- | --- | --- | --- |
| On the server, from plans written by hand | Verbs sent as events for each person, no view mounted | K1 to K4 and R1 to R5 without the conditions on views and reloads, W1 to W6, and the stored results of S2 to S4 | [M5](../../history/plans/compiled-row-runtime/m5-rows-and-composition.md) |
| Compiled from source | The same scenarios, with each compiled plan's counts beside the hand-written plan's | The same | [M7](../../history/plans/compiled-row-runtime/m7-compiler.md) |
| In browsers, compiled from source | A browser per person, through the proxy, with Bea's connection delayed | Every scenario and every condition | [M8](../../history/plans/compiled-row-runtime/m8-client.md) |

T-VERIFY-5 in [Verification](14-verification.md#tests) is the suite. The
six tests of that module that run for every workload run for this one.

## Interfaces to other modules

- [Targets and measurement](01-targets-and-measurement.md) lists this
  workload. It has no latency target.
- [Pattern language](02-pattern-language.md) defines the forms the
  patterns are written in.
- [Data model](05-data-model.md) defines instances, pattern references,
  collections of any kind, and shared text.
- [Labels and policy](08-labels-and-policy.md) defines the row modes, an
  integrity a reader requires, and the settings.
- [Client and rendering](09-client-and-rendering.md) defines the shared
  editor, presence, and how a plan reaches an open session.

## Open questions

- What a chat may constrain about an extension's view, such as its size or
  which controls it may show. A general policy can constrain embedded views
  without closing the set of kinds.
