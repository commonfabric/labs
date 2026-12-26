# A person approves an act on the control of the pattern that the act belongs to

If Ana told her agent to order two loaves, the agent orders them (plan 8, change
9). This plan is about acts that nobody asked for, or whose author wants a
press. The agent prepares such an act where it belongs, for example an order in
the bakery's pattern. Home says "Your agent asks", gives the reason, and leads
to the bakery's own card "2 rye loaves" with its own button "Order". One press
places the order. No JSON and no second question. Until plan 12 opens parts of
other spaces in a page, Home shows a link in place of the card. This carries out
statements 6, 8, 9 and 12 of the guide.

**Decided by the owner:** Ana approves an act on the act's own control. The
proposals pattern goes away.

**Assumes:** such an act is prepared by an ordinary verb of its pattern. If an
agent must be able to propose any verb with any values, the compiler needs a new
kind of export: a view of a verb with given arguments. Changes 3 to 6 stay as
they are.

## Today

Paths are in `runtime/core/` unless they start with `runtime/` or `patterns/`.

**An approved proposal does nothing.** The harness does not send a verb whose
description says `needs_person`. It stores the target's address, the verb's name
and the arguments as JSON text in the person's Home
(`harness/fabric/src/events.rs`). The shell finds that pattern by its lineage
and draws the JSON with buttons (`runtime/shell/src/row/proposals.ts`). The
server accepts the press because it knows the pattern (`CreationPolicy::surface`
in `server/src/directory/gesture.rs`). `approve` stores the status, and no code
sends the target verb. The harness reports "unknown effect"
(`harness/fabric/src/proposals.rs`).

**An approval in a dialog changes who wrote a text.** `dispatch` in
`exec/src/outbox/dialog.rs` replaces the integrity of the arguments that a model
wrote by that of the person who approved. Today only tests reach this branch.

**A trusted control works only on the page of its own instance,** and not where
it is embedded. Plan 12, change 1 repairs this.

**Where a pattern is recognized.**

| Place | Recognizes | By | Instead |
| --- | --- | --- | --- |
| `runtime/shell/src/row/proposals.ts` | proposals | lineage, `system` mark, field and verb names | delete (3) |
| `server/src/directory/system.rs`: `Proposals`, `CURRENT`, `decides`, `Supplied`; its uses in `gesture.rs` (`surface`, `confirmation`), `create.rs` (`open_with`) and `system/publication.rs` | proposals, all releases | hash, verb, argument and view names | delete (3) |
| `server/src/directory/application/event.rs`: `system_admits`, `proposes`; `event/calls.rs`: `receive_call` | proposals, agent queue | hash, the `delegate` argument | the label names the agent (1); delete (3, 4) |
| `event.rs` (three places), `directory/engine.rs`: `supplied.contains`, `harness_target` | both | hash | delete (4). They also choose between the two ways to run an event (plan 5) |
| `Described::system`, tag 9 (`protocol/src/describe.rs`, `runtime/client/src/protocol/describe.ts`, `routing.rs`); `supplied_instance` (`client/src/releases.rs`) | both | hash | delete (4) |
| `server/src/connectors/harness.rs`; `stage_notice`, `progress_marker`, `finish_agent` in `event/issues.rs` | agent queue | hash, field and verb names of `HarnessRequests` | plan 6, the change of the queue |
| `announce` in `event/issues.rs`; `announced`, `home` and `is_request_pattern` in `harness/cf-harness/src/worker.rs` | Home, agent queue | the root of a requester's home, `announceAgent`, `agentNotices`; the plan that the server signs as its request pattern | plan 6, the change of the queue |
| `installHome`, `ensurePersonalRoot` (`runtime/lib-shell/src/row/connection.ts`); `cf/src/install.rs` | Home, profile, proposals | lineage, `Home.owner`, `Home.profileRoot` | default roots as data (6) |
| `roomProposal` in `runtime/shell/src/row/space-act.ts`; `rootTitle` in `membership.ts` | a system root | 64 hexadecimal digits; an output called `name` | the same; only `[TITLE]` (6) |
| `runtime/shell/src/row/directory.ts`, `entry.ts`; `addProfile` in `connection.ts`; `cf/src/retire.rs` | Home | about 15 names of verbs and outputs | plan 10, change 4 |
| `watchInlineSpaces` in `runtime/shell/src/row/panels.ts`; `reviewed_actions` and `endorsed_plans` in the server's settings | Home; configured patterns | a class name; hash | plan 12, change 4; plan 11, change 6 |
| The space instance; the root of a new space | a reserved lineage; a lineage that somebody chose | lineage | nothing: the first is infrastructure without an author, the second is data |

## Target

**The act belongs to its pattern.** The bakery has an ordinary verb that
prepares, and a small instance that shows what was prepared:

```text
bakery.prepareOrder({ kind, count })  -> a reference to an Order instance
Order: shows kind and count
       trusted control "Order", which discloses both and places the order
       exports `title` ("2 rye loaves") and `done`
```

**Preparing shows nothing to anybody new and needs no press.** The bakery keeps
the prepared cards in a collection of the type
`AllowListingSkip<Confidential<Card[], User>>`. `Confidential` makes the person
for whom the agent stored a card its only reader, and `AllowListingSkip` lets a
list leave out the cards that its viewer may not read. The page lists them with
`listWithSkip`, which change 3 of plan 13 makes unnecessary. The runtime chooses
the key of a card. So the other members do not see that a card exists, and its
values keep the limits of what the agent read. The field that receives the order
is declared with `ReleasedByAction` (plan 3), so they get the values only by the
press, or by a statement of the agent for a command. Before events carry labels,
the server puts the read bound of the harness's session on every argument
(`write_bound` in `server/src/session/chain.rs`, IDENT-26). That is not enough
here: an agent that read only the bakery's space adds no limit (plan 2, change
2). So the prepared fields of `Order` declare `Confidential<T, User>`. Plan 13,
change 1 binds them to the person for whom the agent stored them, whatever the
agent read. Without that declaration the members of the bakery read a prepared
value before the press. A pattern whose control discloses stored values, such as
a mail pattern with drafts, already has what an agent needs to prepare.

**A question is a reference with a reason.** The contract, in
`patterns/system/home/asks.tsx`:

```text
type Asked = InstanceRef<{ title: string; done: boolean }>;
type Asking = {
  ask: Verb<{ shows: Asked; why: string }>;  // returns the question's id
  withdraw: Verb<{ id: string }>;
  asks: { id: string; shows: Asked; why: string; asker: Principal }[];
};
```

Home refuses nobody, and draws `why` as the words of the asker. Beside it, a
component `cf-author` draws who wrote the row, from the row's label: "Your
agent" if the label has `AuthoredFor` with the viewer as `principal`, "Ben's
agent" for another principal, and the person otherwise. From change 3 of plan 11
on, the server attaches `AuthoredFor { principal, delegate }` to what an agent
writes. No handler copies this into a field, and no text can imitate it.
`cf-author` replaces `cf-cfc-authorship`, which compares a name that the pattern
supplies with the label and has no control in `runtime/ui`. Any pattern can use
it, for example beside a message. Every pattern that satisfies `Asking` can take
questions, and gets no right by it. The harness uses the root of the person's
own space, unless its caller names another address.

**What the person sees while Home shows a link.** One entry for each question:

```text
Your agent asks                                             today, 10:12
"You wrote that we are out of bread. The bakery closes at 18:00."
2 rye loaves        [Open to decide]   [Dismiss]
```

"2 rye loaves" is the `title` of the prepared instance, which Home reads across
spaces and servers as any pattern can today. If it cannot be read, its place
says why, and the link still works. "Open to decide" is a link with
`href={row.shows}`. It opens the prepared instance as a page of its own, on its
own server. There the person presses "Order" on the bakery's card, which works
without plan 12. Home reads `done` and drops the entry, so the person does not
have to come back. "Dismiss" is an ordinary verb, because it releases nothing.
With plan 12, changes 1 and 3, the card takes the place of the title, and the
link stays.

**How the person learns that something waits.** Today the shell adds "Pending
proposals" to the person's own Home page only
(`runtime/shell/src/row/panels.ts`), and the console of the harness counts the
runs that wait. In the target, Home shows the questions above its tabs and
exports `[TITLE]` to its owner: "Home (2)". The browser's tab shows it while
Home is open. The menu "My Spaces", on every page, already reads the `[TITLE]`
of spaces without a saved name, and does the same for "Personal space". So the
count is one press away on every page, and the shell recognizes nothing. The
run's result contains the link too. Telling somebody who has no page open is a
feature that every pattern needs, and not part of this plan.

**The press** goes to the bakery's space in the person's own session for it, and
not through Home or its server. Then `done` becomes true, and the harness reads
the instance as the agent. The agent cannot press: `verify_gesture` refuses
evidence from an `acts-for` session. The control shows the act and every
argument that it takes from rows (plan 3). Plan 3 also signs the audience.
Whether a control has to show it is a question for all controls alike. The
reason is the asker's text. It is drawn outside the card and is never evidence.

**When something changed in between.** The card shows the new values. A press on
the old ones is refused with "The page changed while you pressed", and after an
update of the bakery's pattern with `PlanChanged`. In place of the title, Home
says "Not found" for a deleted order, and "Waiting for the bakery's server" if
it cannot be reached. The other questions work.

## Changes

| Change | Needs | Lines | Tests | A person notices |
| --- | --- | --- | --- | --- |
| 1. Home takes questions | plan 11, change 3 | +500, −80 | `asks.test.tsx`: the owner sees "Your agent" for a delegate, and not for a page of their own session or on a second device, also after a replay; another person's agent reads as that person's agent; another person sees no question and no count; dismissing works; `why` renders as text; a reference without `done` is refused, by the compiler and again by the server at the call | nothing yet |
| 2. The harness asks | 1; plan 3, change 4 (the declared release); plan 2, change 2; plan 13, change 1 | +350, −300 | `cf-harness/tests/fabric/peer.rs` and the scenario of T-TOOL-14: approved, dismissed, withdrawn, changed before the press, recovery after a restart. A member of the target space who is not the person sees no card before the press, neither in the list nor in a count, and reads the order after it. The change of plan 6 that removes the ceiling repeats this test | The act happens when they press |
| 3. Remove the proposals pattern | 2 | +60, −2,300 | Remove those of T-EFFECT-18 and `an_earlier_release_of_the_proposals_keeps_their_rules`. Add one with a pattern under another name that takes questions | The JSON is gone |
| 4. Remove the rest of the recognition | 3, plan 6's change of the queue | −350 | The existing ones | nothing |
| 5. An approval in a dialog is evidence | nothing; before plan 4, change 5 | +40, −5 | `exec/tests/dialogs_agents.rs`, where `proposal_needs_evidence_for_that_call_and_carries_person_integrity` expects the opposite today: after an approval, a field that asks for the person's own words refuses the model's text, and a field that asks for a press accepts it | nothing |
| 6. Default roots are data | last, after everything else in this plan | +250, −400 | A deployment with a different Home, whose owner input has another name | nothing |
| 7. A name beside a text comes from the label | 1 | +200, −120 | The tests of the four patterns: Ben types "Ada" as a name, and everybody sees that Ben wrote the text; an identity that Ada typed in reads "entered by Ada" | "Ben", where a page now says what Ben typed |

1. **Home takes questions.** Add `asks.tsx`, the entries with the link, and
   Home's `[TITLE]`, which `panels.ts` reads. Add `cf-author` to `runtime/ui`,
   `compiler/src/table.rs`, `verify/src/plan/sections.rs` and
   `client/src/render/sinks.ts` in place of `cf-cfc-authorship`, and convert
   `patterns/examples/cfc-authorship-chat`. The browser's core gives it the
   authors in the label. Home draws the newest 20 and a count, with "Dismiss all
   from this asker". Give `patterns/examples/` one pattern that prepares and
   confirms.
2. **The harness asks.** A tool `fabric_ask` takes an instance and a reason. A
   call to a verb whose fields ask for evidence returns the class `evidence` if
   it has none, and says: state the person's words if they asked for this.
   Otherwise, or if the author wants a press, prepare the act with another verb
   of the pattern, then ask. `asks.rs` replaces `proposals.rs`. `done` gives the
   instance as the result, and a question that is gone before gives `declined`.
   The branch for `propose` in the recovery in `events.rs` goes.
3. **Remove the proposals pattern.** Delete `patterns/system/proposals/`,
   `proposals.ts` and the rows (3) of the table under [Today](#today), except
   `Supplied::contains` for the queue. `EndorsedSurface` loses its view.
4. **Remove the rest of the recognition:** the rows (4) and
   `harness_requests_plan`. The queue is then the outbox of a service of kind
   `agent` (plan 6), and not a pattern.
5. **An approval in a dialog is evidence.** In `dispatch`, remove
   `value.integrity = person.integrity`. The text keeps the label of the call's
   row, so the model stays its source. The verified approval goes to `stage` as
   evidence of its own, bound to that row. The limits that the approval adds
   stay.
6. **Default roots are data.** The signed description lists, for each purpose
   ("home", "profile"), a source, a lineage and the inputs to bind, each to a
   constant or to "the creator" (`principal_input` in the lock marks inputs that
   hold a person). One function in the server creates the root, and
   `installHome`, `ensurePersonalRoot` and `cf` call it.

7. **A name beside a text comes from the label.** Topics, Shared note and Lunch
   Poll store the name that somebody typed and draw it as the author, with
   nothing that says who really wrote the text. They use `cf-author`, and a
   typed name remains as a nickname beside it. The page of a profile lists
   "External identities" (`patterns/system/profile/main.tsx`). The label of each
   says only who published it. Nothing records whether an outside service
   confirmed it, although the records are called `VerifiedIdentityRecord`. So
   the page says "entered by Ada" beside each. An identity that a service
   confirmed needs evidence from that service, and is not part of this change.

## Stored data, running clients and cost

- Drop the proposals in existing Homes. No approved proposal ever ran. An older
  shell says "Proposals unavailable" until it reloads.
- Delegations that name `propose` need `ask` and `withdraw`. An agent without
  them says in its result that it may not ask.
- Measure Home's opening time with 0, 10 and 50 questions in 10 spaces. Each
  costs one read there, and later one mounted card.

## Risks

| What could go wrong | What prevents it, or shows it |
| --- | --- |
| An agent that follows a mail asks for a press in a pattern of an attacker | As with a link: the press releases only what the card discloses, and only limits that this person may lift |
| The reason says "press to cancel" | It is drawn as the asker's words, outside the card. The test in 1 checks that it cannot contain a control |
| An outer pattern covers or restyles the card | Plan 3's change that a press counts only if the person could see the control. It lands before plan 12, change 1 |
| An agent or a pattern fills Home with questions, or with references to a server of its choice | The newest 20 and a count; "Dismiss all from this asker". That server learns when Home is open, as with every reference |
| An agent drives a browser in which the person is signed in | The press looks like the person's. A browser that an agent drives must open the fabric with a session that acts for the person. Test it in `runtime/agent-browsing/` |
| A pattern offers no way to prepare | An act that needs no evidence needs no question: the agent does it under its delegation (most deletions and settings). Where nobody asked for the act, and the control takes typed input or the act is a verb of the space instance (invite a person, change a role, delete a space), the agent gives a link and the person fills in the values |

## Specification

- Remove EFFECT-54, T-EFFECT-18 and the text on tag 9 in READ-4. READ-19: the
  description says which evidence a verb accepts (plan 8, change 9). TOOL-19 and
  T-TOOL-14: the harness asks and follows the instance. CLIENT gets a
  requirement for `cf-author`: it draws only what the label says.
- EFFECT-45 becomes: "Where an act needs evidence and the person has not asked
  for it, an agent prepares the act in the pattern and asks its person with a
  reference to it. The person's press on that pattern's control commits it."
