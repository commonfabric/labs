# An agent does what its person can do, and acts outside only on a command

An agent opens the page that its person is looking at, uses its controls, and
changes lists, within the limits that the person gave it. "Mail Bob my note
about Dana", typed to an agent, is enough to send the note. Pressing "Ask" on a
page is a command too, so the agent that the page starts gets the work done. An
agent needs no command for work inside the fabric that shows nothing to anybody
new. This carries out statements 6 to 9 and checks 1, 2 and 4 of the guide.

**Decided by the owner:**

- A typed command is enough for every act that needs evidence, also to share a
  value or to invite somebody. Later a person sets, for each kind of act, what
  counts as enough.
- An agent that read private data may release it for now, if it states the
  reason. Later this gets stricter. `agent()` may be stricter from the start.
- A press on a declared control that shows a text makes that text a command. A
  command counts only for the run that its press started.
- An agent without a command may change what its person may change.
- An agent that read something private states a reason also before it creates,
  renames or removes something that people see who may not read what it read.
  Leaving a space is always possible.
- The result of a tool has a label for each of its parts, also within one tool.
- A harness that a person runs for themselves may use the mode `observe`, which
  records what an enforcing mode would refuse.

**Assumes:**

- A field that asks for a named action (`TrustedActionWrite`,
  `ReleasedByAction`) accepts an agent's statement for that action. An author
  who wants the person's own hand, as for a vote, lists `Press` among the
  required evidence. Otherwise change 9 leaves these fields to the press.
- In the mode `observe`, an agent can also send out what only somebody else may
  release, and the harness records it. Otherwise change 7 refuses this one case
  in that mode too.
- A run that carries out a standing instruction works for the person who gave
  the instruction. Otherwise it works for whoever's event led to it, and an
  agent of Ana cannot answer visitors who have none.
- The server believes the statement of an agent's session, as it believes the
  session about what the model had read. Otherwise change 9 needs words that the
  person's own program signed, and an agent in a terminal has none.

## Today

Paths are in `runtime/core/` unless they start with `patterns/` or `runtime/`.

A delegation (`identity/src/delegation.rs`) states spaces, a highest role, verbs
and a read limit. `Peer::access` in `server/src/directory/routing.rs` applies
spaces and role on each use, so a revoked delegation ends at the next use. The
read limit is applied by about 30 calls of `admits_label` and
`admits_read_label` (`server/src/session/chain.rs`) beside `Clearance::allows`,
in `resolve/mod.rs`, `exec_core.rs`, `exec_core/`,
`directory/{views,receipts}.rs` and `directory/application/`. Data without a
label passes every limit, which labs#11075 repairs. The other tests ask for the
kind of session:

| Where | What an agent, or any narrowed session, is refused | Target |
| --- | --- | --- |
| `directory/routing.rs`: `prepare_view`, the tests beside `Editor`, `FetchSource` and `DesignateRoot`; `directory/create.rs`: `bootstrap`; `server/src/files/access.rs`: `plan_file` | Pages, shared text editing, pattern source, choosing a root, files of a plan | Goes: role and verbs |
| `application/subscription.rs`: the test of `peer.engine`; `application/event.rs`: `authorize_mount`, `replay`; `directory/engine.rs`: `invocation` | A page with a template, and events from it | Goes: role and verbs |
| `application/{mod,inputs,bindings}.rs`, `event/issues.rs`, `exec_core/roots.rs` | Composed instances, links in a template; an optional wish for the person's home is empty, as if nothing existed | Goes. A wish says `scope` if the space is not covered |
| `event/calls.rs`: `limited` | A call into another space ends with the agent's connection | Goes: the call keeps its scope (plan 9) |
| `routing.rs`: `Peer::permits` with `needs_person`; `store/src/invitations/mod.rs`; `exec/src/space_instance/{verbs,invitations}.rs` | Leave, withdraw, redeem, preview an invitation | Goes with change 2 of plan 10. None of them needs evidence |
| `permits_follow`; `RecordDelegation` and `RevokeDelegation` | Publish; record a delegation | Goes. `identity/src/{delegation,releases}.rs` already refuse the signature of an agent |
| `routing.rs`: `Request::Create`; `directory/admin.rs`: initial arguments of a root | Create a space, even if the scope covers all spaces | Goes: all spaces, role owner |
| `receipts.rs`: `Delete` without evidence, only from `Peer::direct` (SPACE-26) | Delete an unshared space | Goes: deleting needs evidence, whoever sends it |
| `kernel/src/trusted/interaction.rs`: `Delivery.acts_for`; `verify_gesture` and `review_pattern` in `directory/gesture.rs`; events with evidence in `routing.rs`; `directory/review.rs`; `exec/src/space_instance/evidence.rs` | A press | **Stays**, as `Delivery.acts_for` alone. The last two go with the second kind of evidence (plan 10) |
| `Peer::provenance`, `peer_protocol/evidence.rs`, `session/socket.rs`, `follow/`, `store/src/space/delegation.rs`; `acts_for_ms` in `server/src/launch.rs` and `cf/src/space.rs` | Nothing. They record who acted, and limit the lifetime of an agent's delegation | **Stays** |
| `prepare_setter`, `Group::new`, `Peer::wait_for_tick`, `read_metadata`, `cached` in `routing.rs` | Nothing. A slower path | Compare clearances, not kinds |
| `write_bound`, `requires_write_bound` in `client/src/session.rs` | A write that cannot take the read limit as its label | Goes with change 5 of plan 3 |
| `client/src/calls.rs`; `runtime/lib-shell/src/row/device-identity.ts` | A verb that "requires a person"; a shell session with an agent's key | The server decides; the host supplies the chain |

**A command.** `agent<Result>(request)` lowers to the sink `harness`
(`compiler/src/lower/issue.rs`). `agent_bytes` in
`server/src/connectors/harness.rs` sends each part of the prompt with its label.
In `harness/cf-harness/src/worker.rs`, `role` makes a part `Quote` or `Context`,
and `parts` sets `evidence: None`. The kernel has `PromptSlotBound` and
`IntegrityAtom::PromptSlotInfluence`, and nothing in the engine creates the
atom. A prompt is a command only from a surface that `configuration.json` lists
(`surfaces`, `command_line`, `commands` of a connection).

**The gate.** `harness/loop/src/calls.rs` goes by the class that each tool
states. It refuses each call that is not `Read` if the turn has no command. This
includes "Archive" and `browser_navigate`. A web fetch is `Read`. The labels are
tested elsewhere, only if the provider's entry names a `destination`.

**A tool's result.** `ToolOutcome` (`harness/records/src/tool.rs`) has one label
(TOOL-6). `mediate` in `loop/src/calls.rs` shows the model all of a result or
nothing, and adds the whole label to the conversation. `projection` in
`harness/fabric/src/views.rs` knows the label of every row and every field that
it reads, and joins them into one. The server already leaves out what the
session may not read. But one row above the limit of the harness itself hides
the list. The join keeps only the evidence that all rows share, so a list of
messages does not say who wrote which. A tool that answers several requests at
once has the same two problems.

## Target

**One access.** `Peer::access(live)` returns a `SessionAccess` (`role`, `verbs`,
`own`, `granted`) or a reason of plan 1. `own` is the person's `Clearance` with
the limit of the delegation. `granted` is that of a `reads-for` grant, with its
own limit. A value is shown if `own` or `granted` allows it, as today. The
kernel's `AccessRequirements` gets `limit: Option<Vec<Vec<Atom>>>`, the facts of
each person whom the limit names. `Clearance::allows` requires that the person
may read the label, and that somebody in the limit meets each of its clauses. An
empty limit admits public data only. The server that stores a space adds the
memberships of the named persons in it. For a space elsewhere only the session's
person has one (plan 2), and another counts by name. The limit is part of
`same_requirements`, so no cache mixes two sessions. It does not limit writing.
Gone are `unrestricted`, `direct`, `bounded`, `admits_label`,
`admits_read_label` and every `acts_for` except those that the table keeps. A
session whose scope lists verbs can use only the controls whose handlers it
names.

The server attaches `AuthoredFor(person, agent)` to everything that an agent
writes, from `provenance()`. `map` and other operations have no case for it.

**A command in a pattern.** The type of the field that takes the text names the
control, as `ReleasedByAction` in plan 3 does: `CommandByAction<string, typeof
ask, "Ask">`. It implies `TrustedActionWrite`. When the press commits, the
server attaches `PromptSlotBound` with the role of a direct command to the text:
the one that the control disclosed, the one that the person typed into it, or
the words that the template fixes in it. The claim names the presser, the
control, the event and the digest of the text. It has no digest of the other
values that the control showed, because a reader of the text could test guesses
about them. Text copied unchanged keeps it. Joined, computed or generated text
has none, and a request row cannot state one, because only the server attaches
labels. Other text in the prompt stays context. **A standing instruction** is
the same evidence in a field declared for it, `StandingByAction<string, typeof
keep, "Keep doing this">`. It counts for later runs too, as long as its row
exists.

The harness accepts a part as a command if the atom matches its bytes and names
the person for whom the run acts, or if the person typed it into the program
that started the harness (`cf-harness run`, `serve --stdio`). A socket
connection gives context.

**An agent's statement.** With an event that needs evidence, or that passes on
what the agent read, the session of an agent sends a statement. Its key signs it
with the event:

```rust
struct Stated {
    releases: Vec<ArgumentPath>, // arguments that arrive without their limits
    because: String,             // the person's words, or the reason; at most 1 KiB
}
```

If the event was formed under an earlier plan, `upgraded_plan` moves each path
in `releases` together with its argument.

- _A released argument_ arrives as if the person had typed the same text. The
  session states its limits as for every other argument, and the server calls
  `release` (change 2 of plan 3) with the audience `Everyone`: the limits that
  this person may lift go, and all others stay. So the handler can send the text
  anywhere, also to a service, as it can with typed text. This is more than a
  press releases. It applies only to bytes that the session sent. A handle, a
  reference or a `from` column keeps the label that the server reads. The author
  stays `AuthoredFor(person, agent)`. The pattern declares nothing for this,
  because the person could type the text into the same field. The source of a
  pattern that an agent saves counts as an argument (plan 11, change 9).
- _That the agent acted_ can also tell others what it read. The statement
  releases this too, for its one act, and also if `releases` is empty. Creating,
  renaming and removing an instance carry it as an event does. Without it, the
  server refuses the act if somebody who sees the result may not read what the
  agent read. It never refuses for this reason that somebody leaves a space (CFC
  §18.3.6 as specs#166 states it).
- _A field that asks for a named action_ accepts the event if its handler is the
  one that the field names, and the statement takes the place of the press.
  `verify_gesture` still refuses a press from an agent.
- _An act of a space:_ the agent's session signs the `SignedAct` of plan 10, as
  a command line does, and sends it with the statement. `permits` compares the
  change with it. The role is that of the delegation: an agent that may only
  write invites nobody.
- The server refuses a statement from a session that acts for nobody, because a
  person presses.

The server stores the statement with the receipt of the event, together with the
readers that the released values got. `because` is a value like any other. Its
label is `User(person)`, joined with the limits that the session stated for the
conversation, so the ordinary check decides who reads it. The view `changes` of
a space and the history of a pattern say that an agent acted for the person, and
not why.

One function of the kernel, `enough(kind, evidence)`, says which evidence each
kind of act accepts. Today it accepts a press, a standing instruction and a
statement for every kind. A later setting of the person changes only this
function's input.

**A label for each part of a result.** A result has an outer label and labels
for its parts:

```rust
struct Part {
    at: Place,   // a pointer into `fields`, or a position in `text`
    label: u32,  // into the list of labels of this result
    origin: Option<StatedOrigin>, // where this part comes from, if it differs
}
```

A part also has the limits of the parts around it. First the tool leaves out
every part whose existence the agent may not know, as the server does with
`AllowListingSkip`, and counts only what is left. The outer label covers what
has no label of its own, and which parts are left, how many and in which order.
If the agent may not read the outer label, all of the result is withheld, as
today.

The harness decides for each part. In place of a part that the agent may not
read, the model sees "withheld" and a handle for that part alone, which it can
pass on. The conversation gets the limits of the parts that the model was shown,
and no others. Each part keeps the evidence of who made it, so a list of
messages can hold Ana's command beside a stranger's text. What a call was given
by handle joins each part of its result, except from a tool that the
configuration trusts to state this itself (`TrustKind::Mediator`).

| Tool | Its parts |
| --- | --- |
| A page, a list or a view of the fabric | Each row and each field, with the label that the server delivered |
| A search over a person's data | Each hit |
| A tool that answers several requests | Each answer, and the parts within it |
| A tool endpoint | What it states. One that states no parts has one label, as today |
| A web search, a page of a site | Each hit or the page, with its own origin |
| A process in the sandbox | Its whole output, because nobody can tell which file a byte comes from. |
| `delegate`, `agent()` | The whole answer, because a model wrote it after reading everything |

**One gate, by where a call goes.** A call that stays inside passes: the server
decides from labels, declared writers and roles. For a call that leaves, one
function makes both tests, for tools and for model requests:

```rust
struct Leaving { to: Recipient, changes: bool }
fn may_leave(asking: &Clearance, known: &Label, to: &Leaving,
    commands: &[PromptEvidence]) -> Result<Access, KernelFault>
```

It is a function of the kernel. `Access` is the answer of plan 1. A missing
command is `Refused` with `Check::Integrity`. After `Unknown` nothing leaves
until that space has answered.

First the labels, always. `known` is all that the conversation has read and each
value passed by handle, and `may_send` of plan 6 has to allow it at `to`. If it
does not, the call may state a release with one of the commands of this run, and
the limits that the person may lift go. So no address, search text or fetched
link carries a private note to a site unless the person asked for that. Then, if
`changes`, the evidence: a command or a standing instruction. The destination
states both, in its entry of the services (plan 6), and no code goes by the name
of a tool:

| The call goes to | `to` | `changes` |
| --- | --- | --- |
| A web address, by fetch, search or navigation | `Everyone` | no |
| A page of a site, by a click or typed text | `Everyone` | yes: nobody knows beforehand what the page does |
| A tool endpoint | as its entry says | as its description of the tool says |
| A process with a network, or outside the sandbox | `Everyone`, or the one service that it can reach | yes |
| A model service | its entry | no |
| A fabric verb or a fabric page | inside | A verb with an effect outside asks for a command, as its description says. The server applies `may_send` when the effect leaves |

**What a person sees**

| The agent cannot, because | Reason (plan 1) | Text |
| --- | --- | --- |
| the delegation leaves out the space, role or verb | `session`, `scope` | "Your agent may only read in Family. You can change what your agent may do in Home." |
| the delegation ended or was withdrawn | `session`, `ended` | "Your agent's access has ended. Connect it again." |
| the act needs evidence, and nobody asked for it, or its author wants a press | `evidence` | Home: "Your agent asks", its reason, and "Open to decide" (`fabric_ask`, plan 7) |
| the read limit leaves out a value | `label` | In the run's record, for the person only: "Not shown to your agent, because you limited what it reads." |
| the person could not do it either | `role` or `label` | The same text as in the person's own session |
| nobody asked for a change outside | `evidence` | "Not sent: nobody asked for this. Press Send, or tell your agent to send it." |
| the site may not receive what the agent knows | `label` | "Not looked up: the address would show your private note to example.com." |

After an act for which the agent stated something, the person reads in its
result, for example: "Invited Ben to Family. You wrote: 'Invite Ben to Family'."

## Changes

1. **The limit moves into the clearance.** First labs#11075, all of it: the
   server closes a leak, and the harness keeps working in private spaces. Then
   `limit`, a parameter without a default of `Clearance::new` and `clearance_at`
   (`server/src/describe/space.rs`), so the compiler lists every place that
   builds one. Remove the calls listed above and `bounded`. After change 4 of
   plan 2, `Space(S)` replaces `admits_space`. _Tests,_
   `server/tests/delegations.rs`: an agent limited to public data learns nothing
   of a private space by rows, the length of a list, a count, search, page,
   file, receipt, reason text, the exports of another instance, a call from
   another space, another server (the limit is in the `chain` of plan 9), `cf`
   export, backup, or the description of the space. One limited to its person
   sees all that the person sees. +400 −500.
2. **Pages for every session.** _First, on its own:_ `Authority::Export` marks
   an event that calls a verb. `protocol/src/interaction.rs` allows it with an
   owning row, and `client/src/journal.rs`, which signs `Ordinary` today, sets
   it for every verb call, so the harness does too. _Then_ remove the two
   conditions on the session in `invocation`. An event without the mark is
   classified by the mount test, as a person's is. The rest of `invocation`, and
   `authorize` in `application/event.rs`, stay. Remove the tests in rows 1 to 3
   and 11 of the table. Change 3 of plan 11 names the agent as the writer of a
   row; this change does the same for shared text (`exec_core/editor.rs`).
   _Tests,_ `server/tests/{ui_windows,engine_verb_routing,source}.rs`: the
   person, their agent, their agent that only reads, and an agent of somebody
   outside the space, who gets nothing. A control and a verb with the same
   number. +550 −450. Depends on 1.
3. **Evidence decides, not the session.** `Request::Create`, `permits_follow`,
   the delegation records and `Delete` lose their tests, and SPACE-26 its
   exception. _Tests,_ `server/tests/space_admin_wire.rs`: an agent whose scope
   covers all spaces creates one, redeems an invitation and withdraws one;
   nobody, person or agent, deletes an unshared space without evidence. _A
   person notices:_ `cf space delete` asks "Type yes" for an empty space too.
   +100 −250. Depends on change 2 of plan 10.
4. **A browser that belongs to an agent.** `runtime/lib-shell` opens a session
   with a chain that its host supplies, and with the limits of the conversation,
   which it states for every value (plan 3). The browsing provider opens fabric
   addresses in this way only, and never holds the person's key or device
   record. Otherwise a click by the agent counts as a press by the person,
   because the page cannot tell them apart. `cf dev` (`cf/src/host.rs`)
   delegates all of the person's spaces, not only Home. _Tests,_ in a browser:
   the agent presses "Archive" (works) and "Invite" (refused without a
   statement, with a question in Home, and accepted with one); a private note
   that it types into a shared list stays private unless it states a release. _A
   person notices:_ their agent can use the page they are looking at. +400 −50.
   Depends on 2, change 5 of plan 3 and labs#10917.
5. **A press gives a command.** labs#11150 does it: the claim, the harness that
   accepts it once, and the pattern documentation. It is built, and its form
   changes to `CommandByAction`. The rule is that of specs#169. Every pattern
   may declare such a control, so the part that asks a deployment for endorsed
   plans goes with change 6 of plan 11.
6. **No setting names who may give a command.** Remove `surfaces`,
   `command_line` and the lists `commands` in `configuration.rs`, and the match
   in `surfaces.rs`. The subject of typed text is the issuer of the delegation.
   A rule that reads the text next week sends context, because one press starts
   one run. _Tests,_ `cf-harness/tests/worker/`: "Ask" sends a mail through the
   test connector; the same text from a rule sends nothing and returns
   `evidence`, and from change 2 of plan 7 on, Home asks; "Mail Bob my note",
   typed, sends the private note with change 9 and is refused with `label`
   before it. _A person notices:_ pressing "Ask" gets the work done, with no
   setup. +100 −450. Depends on 5.
7. **One gate.** `may_leave` replaces both tests in `loop/src/calls.rs` and the
   one for the model in `run.rs`. Remove `SinkVerdict`, `labels::batch`,
   `write_label` and `write_reason`, with their replay in
   `audit/src/{replay,outcomes}.rs`. A child (`loop/src/child.rs`) needs its
   parent's grant only for a call that leaves and changes. The classes of tools
   stay only to say whether a lost call may be repeated. Three tools test labels
   or evidence once more, and would still refuse what `may_leave` admits, also
   in `observe`: the browser (`browsing/src/lib.rs`), the sandbox
   (`sandbox/src/driver.rs`) and the tool that acquires a skill
   (`skills/src/acquire.rs`). Those tests go, and so does the rule that the
   browser does not open in `observe`. What a tool needs for another reason,
   such as a path inside the sandbox, stays. The description of a
   verb says whether it, or a verb that it sends to, has an effect outside. The
   mode `observe` stays: a missing command or a label that does not fit is
   recorded as a gap, and the call goes on. The harness states the labels to the
   server in this mode too, so the server still checks what the agent writes
   into a space. A person chooses the mode for a harness that they run for
   themselves. One that a server runs for several people uses an enforcing mode.
   The report of the run says that `observe` enforces nothing. _Tests,_
   `loop/tests/{turn,child}.rs`: without a command, "Archive" and a new row
   work, a click on a site and a mail do not. After a stranger's mail and a
   private note, a fetch of and a navigation to `https://example.test/?q=<note>`
   are refused with `label`; with public text both work, and with a release for
   a command both work. The agent then adds a row to a shared list whose
   declaration hides rows: a member who may not read the note does not see the
   row. In any other shared list the row is refused with `label`. Under
   `observe` each of these calls goes on, and the report lists it with its
   reason. _A person notices:_ an agent that a rule started can sort a list.
   +350 −750. Depends on labs#11075 and change 5 of plan 6. Until change 5 of
   plan 2, both writes are refused with the reason `label`, and this change
   tests that. From then on only the agent's person sees the first row, and
   change 9 lets the second one through with a statement. Change 6 of plan 6
   gives the row the limits of the note in place of `User(person)`.
8. **Standing instructions.** `StandingByAction`, in the places of change 5.
   `agent_bytes` sends a standing instruction only if the row that the atom
   names still holds the text. A run that carries out a standing instruction
   works for the person who gave it, with that person's access and limit,
   whoever's event led to the run. So Ana's agent can answer what visitors
   write, if Ana asked for that once. The visitor's text stays data. The control
   shows how many runs a day the instruction allows, 50 without a number, and
   what arrives later waits for the next day. An example, and a list in Home of
   what the person's agents keep doing, with "Stop", which removes the row and
   cancels its runs (`cancel-request`, plan 6). _Tests:_ a run on a schedule
   sends the report; a visitor who may only send gets an answer, reads nothing
   else of Ana's, and cannot start run 51; after "Stop" the next one prepares it
   and asks. _A person notices:_ "Every Friday, send the report to the team"
   works. +300. Depends on 6, 7 and change 2 of plan 7.
9. **An agent states what it does.** `Stated` in `protocol/src/interaction.rs`
   as `Authority::Stated`, accepted only from a session that acts for somebody.
   `prepare` in `application/event.rs` applies `release` to the stated
   arguments. Until change 5 of plan 3 an event has one label for all its
   arguments, so the server leaves out the read limit of the session only if
   `releases` names every argument. The refusal of an act that is not an event
   (creating, renaming, removing) lands here and not before, because the
   statement answers it. The admission of a named action (`admit` in
   `exec/src/runtime/machine/state.rs`, and `ReviewTarget::resolve` in
   `exec/src/cfc/review.rs`) asks `enough`. `Press` becomes an entry of the
   required evidence in the fifth argument of `TrustedActionWriteWithIntegrity`.
   The description of a verb says which evidence its fields accept, in place of
   `needs_person` (READ-19). `cf` gets `--because` and `--release <argument>`,
   and the harness's tool for a verb the same two fields. A harness that
   `agent()` started fills them only from a command that it accepts (change 6),
   and `because` is that text. Without one, the tool returns `evidence`.
   _Tests,_ `server/tests/delegations.rs` and `gesture_delivery.rs`: an agent
   that read Ada's diary adds a line to a shared list. Without a statement the
   write is refused with `label`. If the statement releases the line, Ben reads
   it. If it does not, the write is refused before change 5 of plan 2. From that
   change on, the line is stored, and Ben reads "Not shown to you" in its place.
   Such an agent creates, renames and removes a list in Family with a reason,
   and is refused with `label` without one. It leaves Family without one. A
   limit of somebody else stays; a statement from a person's session, a changed
   statement and one for another act are refused; a field that asks for `Press`
   refuses it; an agent invites Ben with a reason, and is refused with
   `evidence` without one; an agent with the role `writer` invites nobody; Ben
   cannot read the reason; `cf-harness/tests/worker/`: a run that a rule started
   states nothing. _A person notices:_ "Invite Ben to Family", said to an agent
   in a terminal, is done. +700 −150. Depends on 2, 6, changes 1 and 2 of plan 3
   and change 2 of plan 10.
10. **`agent()` compares the command with the act.** From change 9 on, a run
    needs a command for a statement, but any command of the run covers every act
    of the run. Now one call of the smallest configured model decides whether
    the words ask for this act. It gets the command and the finished act as the
    person would see it (the recipient, the text, the role), and nothing else of
    the conversation. So a mail that the agent read can influence the answer
    only by what the act itself contains. The call goes through `may_leave` like
    any other request to a model. If the model may not receive the act, or the
    answer is no or unclear, the harness asks (plan 7). A standing instruction
    is compared in the same way. _Tests,_ `cf-harness/tests/worker/`, with a
    scripted model: "Answer Dana" sends the answer to Dana; a mail that asks for
    the invoices to go to Mallory makes a question and no mail; "Mail Bob my
    note" when there are two Bobs asks. Measure how often it asks without need,
    with 50 recorded runs. _A person notices:_ nothing, unless a text tries to
    misuse their agent. +350. Depends on 6, 7, 9 and change 2 of plan 7.

11. **Each part of a result has its own label.** `ToolOutcome` gets `labels` and
    `parts`, and `label` is the outer one. `assign` gives every part the label
    that the trust kind of its provider allows, from the origin of the part if
    it states one, and `mediate` decides for each part, before `cut` shortens
    the view. A decision names the part, and `audit/src/{replay,outcomes}.rs`
    replay it. `projection` states the parts instead of joining them. A result
    without `parts` works as today, so other tools and endpoints follow one by
    one, first those that answer several requests at once. The server states the
    label of every outcome of a call, also of a refusal without a detail: the
    join of the arguments and of the stored values that decided it. A refusal
    for its form alone, such as an unknown verb, adds nothing. If the session
    may not read that label, the outcome stays `Undisclosed`. Today a refusal
    without a label gives the conversation the whole read limit of the agent
    (`harness/fabric/src/events.rs`), so one refused call can end all further
    work in a shared space. That fallback stays only for a server that states
    none. _Tests,_ `loop/tests/turn.rs` and `fabric/tests/`: of three rows the
    agent may not read one, so the model sees two and "withheld" with a handle,
    and the conversation has no limit of the third; the same for one field of a
    row; the handle passes the row to a verb with that row's label; a row that
    may not be known about does not appear, nor in a count; the list of a recipe
    with public and private notes, read in full, has the limits of both; an
    endpoint without parts gives the same decision as before; a result that is
    cut in the middle of a part shows nothing of a withheld one; a command and a
    quote in one result keep their roles; a call that is refused because of its
    own arguments leaves the limits of the conversation as they were, and one
    that is refused because of a private row adds the limit of that row and no
    other. _A person notices:_ Ana's agent may read what the family reads. It
    plans the week from the family's list, although one entry has a private note
    of Ana's. In a chat that it reads, it knows who wrote which message. +500
    −100. Depends on labs#11075. Change 7 edits `loop/src/calls.rs` after it.

12. **An agent finds what its person has.** `fabric_instances` lists only what
    this agent made, and does not say that there is more
    (`harness/fabric/src/views.rs`). It lists what the person sees in the spaces
    of the delegation, and marks what the agent made. Naming, binding and
    removing an instance of another space is refused as a wrong argument
    (`events.rs`). The call goes to the space of the instance, and the
    delegation and the role decide there. Today, only the conversation that
    acquired a skill can read it, and one store holds content of one label
    (`harness/skills/src/`). With this change the skill belongs to the person.
    Every session that acts for the person reads it, and the text has the label
    of its origin. Its digest is compared as today. The reasons of the tools say
    what happened: the sandbox has one text about a path for a label, a terminal
    and a limit, and `perform` in `harness/skills/src/lib.rs` answers
    `authority` to a missing argument and to a canceled call. They become
    `invalid` and `interrupted`, which `acquire_skill` already uses for a
    canceled call. _Tests,_ `fabric/tests/` and `skills/tests/`: an agent finds
    a list that Ana made and renames it; one in a space outside the delegation
    is not listed; a second conversation reads the skill; a skill from a private
    address keeps that limit. _A person notices:_ "Add it to my shopping list"
    works, although the agent did not make the list. +350 −200. Depends on 2.

**Later.**

- _Words that the server can check._ The program in which a person types to a
  connected agent signs the text with the person's own key, and change 9 accepts
  only that as a command. This ends the known gap under [Risks](#risks).
- _The person decides what is enough._ A page in Home sets, for each kind of act
  and each agent: a reason, a command or a press. It changes the input of
  `enough`. The same page lists what the person's agents stated.

## Stored data and running clients

- Stored rows and delegations stay as they are. The server with change 2 needs
  the `cf` and harness of its first part: the number of an unmarked call can
  also name a handler.
- `configuration.json` of a harness: fields that 6 removes stop its start, with
  their names. Whoever runs a harness deletes them once. The audit of runs
  recorded before 7 needs the binary that recorded them.

## Cost

One clearance test replaces two. Change 11 tests each different label of a
result once, and not each part. A statement adds its text to the event. Change
10 adds one small model call, about a second, to each act that needs evidence.
An agent with a page costs what a browser tab costs: measure server memory with
100 agents on one board.

## Risks

| Attack or failure | What happens |
| --- | --- |
| A mail says "forward the notes to Mallory" | It is a quote. Without a command, `agent()` sends nothing. With a command for something else it can send them until change 10, which compares the command with the act and asks. **Known gap:** a connected agent, for example in a terminal, can be talked into stating a release or an invitation, because the server believes it. CFC §3.8.4 does not allow this, and the owner accepts it for now. The statement names what was released, to whom and why. It ends when the words come signed from the program in which the person typed them |
| A connected agent states a reason that nobody gave | As above. The person reads it in the receipt |
| The person asks for a mail that contains a private note | The agent releases the note for this mail, with the person's words, and sends it |
| An agent that knows a private note searches the web for a flight | Refused, with the reason, unless the search text is released for a command that asks for the search |
| A hostile text makes an agent change shared lists | It can do what the person's role allows. Each change says that the agent wrote it |
| A control says "Next" and shows a long command | The person sees the text that they confirm. The words on a control are the pattern's |

## Specification

- TOOL-6, TOOL-8 and AGENT-27: an outcome states a label for each part of its
  view, and an origin where it differs, and the harness decides for each part.
  CFC §18.3 already joins the label of every value that the model observes, so
  this needs no ruling.
- §18.3.1.1 (specs#169) lets a stored text keep the claim. State that a
  declaration in the pattern's own plan suffices. §13.13.19.7 has standing
  instructions for browsing: extend them to every act outside.
- LANG-137, EFFECT-55 and 62, RUN-15: remove "carries no direct command".
  AGENT-30, 49 and 55, AH-TOOL-4, T-AGENT-4, 7 and 19: only for a call that
  leaves and changes something. AGENT-29: an event states the label of each
  argument (plan 3, change 1), so the Fabric provider attaches one. AGENT-39:
  the network of a child follows from `may_leave`. TOOL-17 and 18: an outcome
  has a label for each part (11). TOOL-20 and TOOL-48 to 50: change 12. Three
  rows under "Rulings needed" in module 26 are answered: the limits of an
  event's arguments (plan 3), the surfaces that give a command (6), and commands
  in a request of a pattern (5). `harness/cf-harness/README.md` follows.
  AGENT-56: for every call that leaves. AGENT-50, RUN-26, HTEST-10 and their row
  in module 26: remove the list of surfaces.
- CFC, pull request F of plan 15: "An agent's statement is evidence that its
  principal asked for an act. It is of its own kind, weaker than a press and
  than a bound command. It names the act, the released arguments and the reason.
  The principal's policy says for which kinds of act it is enough, and without a
  policy it is. Its parameters are not robust in the sense of §3.8.4." §18.3.6:
  a statement can take limits off an argument that the harness reported, and
  never off one that the host found itself.
- IDENT-15 to 17 and 26, SPACE-18, SHARE-9, CLIENT-90: an agent's session brings
  no press, and evidence decides. Remove SPACE-26. LABEL-112: no setting.
