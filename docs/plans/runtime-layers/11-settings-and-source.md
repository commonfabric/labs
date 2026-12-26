# The same pattern behaves the same on every server, and its source is data

Whether an invitation link works, whether a page says "Ada's agent wrote this",
and whether one bad entry hides a whole list no longer depend on a file of the
server's operator. The source of a pattern has a label, as other data has: an
agent can repair a pattern after it read private data, and either states why the
others may have the result, or leaves it for its person to decide. A restored
space keeps its authors. This carries out statements 2 to 6, 8, 10 and 12 of the
guide.

**Decided by the owner:** the eight rulings on pattern source of 2026-12-22.
Changes 7 to 10 carry them out. They ask for one press for source stored before
labels. After an agent had read something private they ask for one press too,
and the ruling of 2026-12-24 lets the agent state a release instead (plan 8,
change 9). On 26 December 2026 the owner dropped a part of them ("Drop the
check"): nobody is refused an invitation because of the label of a pattern's
source.

**Assumes:**

- Anyone with a link may join once, until the link expires (SHARE-4). If not,
  change 5 leaves `invitation_by_secret` out, and the shell stops offering it.

## Today

Paths are in `runtime/core/` unless they start with another directory.

**Settings.** `CreationPolicy` (`server/src/directory/create.rs`) and `Config`
(`server/src/launch.rs`) hold limits, addresses and keys, and also these:

| Setting (default) | Read in | Effect | From now on | Change |
| --- | --- | --- | --- | --- |
| `require_plan_endorsement` (off), `endorsed_plans` | `CreationPolicy::surface` in `directory/gesture.rs` | On: a trusted control works only if the operator listed the hash of its plan | As with it off: the verified template declares the control | 6 |
| `reviewed_actions` (empty) | `surface`, through `reviews` and `requires_review` | The operator makes a verb of one plan need a press, or changes the inputs of a control | A press is needed where the field or handler declares it | 6 |
| No setting: `Supplied::proposals` (`directory/system.rs`) | `surface` | The decisions of the proposals pattern need a press | Gone with that pattern (plan 7, change 3) | 6 |
| `outcome_policies` (empty) | `application/mod.rs`, `engine.rs`, then `check_delivery` in `exec_core.rs` | The operator gives the result of one handler an extra limit or grant | A result has the label of its values | 2 |
| `release_by_gesture` (off) | Nowhere; `launch.rs` copies it into `CompositionPolicy` | None | The declared release | Plan 3, 4 |
| `successor_trust` | In no configuration; only in tests of the kernel | None | Gone | 2 |
| `record_delegate_authors` (off) | `application/mod.rs`, `application/event.rs` | Off: a field that shows authors stores nothing about what an agent wrote | On: `AuthoredFor { principal, delegate }` | 3 |
| `skip_for_integrity` (off) | `application/compose.rs`, `exec_core/composition/members.rs` | Off: a list that declares `skip` fails as a whole if one row lacks the evidence | On: that row is left out where the list and its provider declare `skip` | 4 |
| `invitation_by_secret` (off) | `exec/src/space_instance/invitations.rs`, `store/src/invitations/mod.rs` | Off: a link for anybody is refused, although the Members dialog offers it | On, once and until it expires | 5 |
| `sender_role` (off) | A flag in about 35 calls of `SpaceInstance::open` and `create` | Off: a member entry `sender` counts as none | On; an owner gives the entry | 5, until plan 10 removes the role |

A configuration with an unknown key stops the server from starting
(`deny_unknown_fields`). `commonfabric/infra` (commit `13b53399`) sets only the
last two keys, to `true`.

**Trust by plan hash.** `kernel/src/succession.rs` decides whether a signed
statement about one plan holds for the next. Production makes none. Following a
release writes a row into `release_succession`, which only tests read.

**Source.** A person who is not an owner gets source and guest files only for a
plan that their open page has loaded (`Shared::plan_file` in
`server/src/files/access.rs`, `FetchSource` in `directory/routing.rs`), so not
with `cf`. An owner gets any pattern of the space, unless the session states a
limit on what it reads (`Live::source_request` in `directory/source.rs`). A
member's agent gets none. A stored revision has no label, so a session with such
a limit may not save either (`Peer::permits_save`, `save_recorded`).

**Recovery.** `Policy::prepare` (`store/src/history/policy.rs`) drops who wrote
a restored value. `Policy::check` then refuses every table or field that asks
for its author or its writers, and one refusal ends the whole recovery or undo.

**Markers.** 234 `RULING-PENDING` comments name 69 requirements. By module 08, a
proposal that allows more waits behind a setting that is off.

## Target

**No setting changes what a label or a declaration means.** A server's
configuration holds limits, addresses, keys and services (plan 6).

**One label for each saved revision.** It covers source, lock, debug section,
plan, interface and the messages of the compiler.

```rust
// exec/src/space_instance/admin.rs
pub enum SourceLabel { Unknown, Known(LabelClassId) }  // no record: Unknown
pub struct Saved { /* as today */ pub label: SourceLabel }
pub fn readable_revision(&self, viewer: &Clearance, plan: PlanHash)
    -> Result<Option<Saved>>;
```

1. **What a save gets:** the label of the revision before it, of the plans it
   links, and what the session's limit adds. A limit that names this space adds
   nothing. An agent whose session states no limit adds its person. A person's
   own save adds nothing and removes nothing.
2. **Who reads a revision:** `readable_revision` alone decides, for source,
   guest files, plans, descriptions, receipts and releases. The viewer satisfies
   the label, and an instance of the pattern is visible to them or they are an
   owner. For a release, belonging to its audience takes the place of the
   visible instance (FOLLOW-7). Everybody else gets the answer for an unknown
   hash.
3. **What a restricted revision does:** a revision is restricted if its label
   has a limit that its space does not have. Whatever such a revision writes,
   computes, sends or reports in a fault carries a clause that names the
   revision, because it can contain something of the source. The clause is
   looked up when somebody reads, like `Space(S)` of plan 2: whoever may read
   the revision satisfies it. When the revision is released, its rows open too,
   and none is rewritten. For a call, the clause joins the label of the result
   and of the detail of a refusal. Whoever does not meet that label gets
   `Withheld` or `Undisclosed`, as today, and that answer carries no clause.
   Every other revision, which is nearly every one, adds no clause.
4. **A save that would close a pattern for somebody who can read its current
   revision** is installed only with a release, or it is a draft. Members who
   cannot read the current revision (item 5) do not count. The same holds for a
   merge, a followed release and the restoring of a revision. An agent can state
   the release and its reason (plan 8, change 9). Then the revision loses the
   limits that the agent's person may lift, and is installed at once. Without a
   release only its author sees the draft and can run it. A trusted control says
   "Update for Family? Your agent read your calendar." One press by the person
   whose data it was releases that revision and installs it. The changes to the
   source can be opened there. A release for everyone shows them.
5. **Somebody who comes into the space later** is let in, by an invitation or
   through a group ([plan 16](16-groups.md)). Nothing about its patterns is
   checked then, because nobody receives a value at that moment. Where they may
   not read a revision, they see "Not shown to you" in the place of that
   pattern, and in the place of its rows elsewhere. That tells them nothing
   about the source, since they may see that the instance is there. A request
   for the hash still gets the answer of item 2. The rest of the space opens.
   Whoever may release the revision can do so at any time: "Show Trip list to
   Family? Your agent read your calendar." The control that invites somebody can
   offer this too, and works without it.
6. **A release of a pattern for the members of a space** has that space's label.
   An owner of another space can install it there if they may read the release
   themselves. A follow reads each release as that person (FOLLOW-17 and 42), so
   the server needs no access of its own. Items 3 to 5 then hold there for
   everybody else. An update that would close the pattern for somebody there is
   not installed, and the page says why. A fork keeps the label of its original,
   so the same rules apply to it.
7. **Source stored before labels is `Unknown`.** People and sessions without a
   limit read and save as today. A session with a limit does neither until an
   owner presses once for the whole space, on a list of its patterns that says
   that an agent may have written them. The patterns keep working for agents.

## Changes

1. **Markers and the rule about them.** Move the decided requirements in
   `tasks/check-ruling-markers.ts` to `ruled` and delete their comments. Module
   08 loses the sentences about settings and about holding back the deployment,
   and with changes 2 to 6 the settings table. `decisions.md` loses the last row
   of its rulings. A marker whose refusal ends elsewhere goes with that change.
   _A person notices:_ nothing. +80 −250.
2. **Remove what no deployment sets or makes.** `outcome_policies`,
   `OutcomePolicy`, `exec_core::Observation` (not the type of that name in
   `directory/measurement.rs`), `guarded_outcomes`. `kernel/src/succession.rs`,
   `trusted/succession.rs`, `Transaction::plan_trust`,
   `verify/src/succession.rs` (keep `PlanSource`),
   `exec/src/upgrade/succession/trust.rs`,
   `store/src/space/follow/succession.rs`, `server/src/source/succession.rs`,
   the evidence in `upgrade/follow/mod.rs` and `follow/stage/replay.rs`;
   `Succession` and the types `Succession…` beside it in `ir/src/plan/`;
   `record_succession`, `successions` and `stored_succession` in
   `store/src/binding/source.rs`. The record of which plan replaced which stays:
   `succession_history` and `exec::upgrade::Succession` (LIFE-62). _Tests:_
   `exec/tests/follow/host.rs`: a followed release installs, replays, and its
   writer list names the new handler only. New: when an owner saves changed
   source, a field that names its writer keeps its rows and their author, and
   the handler still writes. A caller outside a result's label does not read it.
   _A person notices:_ nothing. +100 −2,900.
3. **Agents are named as the writer.** Remove the flag in `event.rs` and
   `application/mod.rs`; plan 8, change 2, adds shared text. _Tests:_
   `client_server.rs`: a row says that the agent wrote it for Ada; it does not
   satisfy a field that asks for Ada's own words; Bea's agent cannot write as
   Ada's. _A person notices:_ "Ada's agent wrote this". +40 −60.
4. **`skip` decides.** Remove the flag, then `CompositionPolicy` and
   `/api/composition-policy` with plan 3. _Tests:_ `composition/members.rs`,
   `workloads/chat-extensions`: with `skip` the other entries appear; without
   it, or without it at the provider, the list says why it fails. _A person
   notices:_ one incomplete entry no longer hides the chat. +60 −150.
5. **Links and senders without a switch.** Three steps, 11.5a to 11.5c in the
   overview. (a) The code acts as with `true`, ignores both keys, and logs one
   line for each. (b) When every host runs (a), `commonfabric/infra` removes the
   keys. (c) When (b) is applied on every host, the fields and the flag of
   `SpaceInstance::open` go, the error for an unknown key says "remove this
   key", and (a) is the oldest build to go back to.
   `check_sender_write_owner_readable` goes with (a). _Tests:_
   `store/tests/invitations.rs`, `space_admin_wire.rs`: a link lets one person
   in; the second person and an expired link are refused; a person with only an
   entry `sender` sends to a verb that admits senders and nowhere else, and
   reads nothing. _A person notices:_ links work on a server started with
   `bin/cf start`. +120 −350.
6. **The operator names no plan and no control.** First (11.6a in the overview)
   remove `require_plan_endorsement`, `endorsed_plans`, `reviewed_actions` and
   their lookups in `surface` at the calls between instances (labs#11123) and at
   rules for new members (labs#11129). `reviews` and the lookup of
   `Supplied::proposals` stay until plan 7, change 3, or its decisions would
   need no press. Then (11.6b) remove them with `Surface`, `SurfaceKind`,
   `EndorsedSurface`, `ReviewNonce::kind`, the branch of `Live::review_pattern`
   without a template, `ReviewState::endorsements` and `Refusal::Endorsement`.
   _Tests:_ `reviewed_surfaces.rs`, `gesture_delivery.rs`, `t_tgt_15.rs`: a
   declared control works on a server without settings; changed values, another
   person's press and a control of another plan are refused. _A person notices:_
   nothing. +200 −900.
7. **One function decides who reads source.** It carries out items 1 and 2 of
   the [Target](#target), which holds the rulings of 2026-12-22. It adds
   `readable_revision`, with every revision `Unknown`: the answers stay as
   today, except that a visible instance of the pattern replaces "the page has
   loaded the plan". Remove both arms in `routing.rs`, `current_delivery` and
   `can_read_lineage_source` as checks. _Tests:_ `server/tests/source.rs`,
   `files.rs`, `cf/tests`: a reader with `cf` reads source, lock and debug
   section of a pattern in use; an unused pattern only an owner; a stranger, a
   removed member, a member's agent and a session with a limit get the bytes of
   an unknown hash. _A person notices:_ `cf` and "New room" work for a member.
   +250 −250.
8. **Revisions have a label.** Items 1 to 5 and 7 of the target, without the
   draft and the release: the class in the admin log, branch log and release
   material; the clause of item 3 in the kernel, and its lookup; the test of
   item 4 at a save, merge, follow and restore; the owner's press. The server's
   log gets no text of a restricted revision: today it contains names from the
   source of a pattern (`report_trigger` in `event/issues.rs`,
   `connectors/http.rs`, `fits` in `compose.rs`), and gets the identifiers of
   the instance and of the event in their place. It gets no hash of the plan
   either, because the hash depends on the text. Then `bounded` goes from
   `source_request`, `permits_save` and `save_recorded`. Until change 9 an agent
   without a limit saves as `Unknown`, and a save that needs a release is
   refused with the reason `label`. _Tests:_ `source.rs`: an agent limited to
   the space saves, and Ben gets it; an agent limited to Ada saves in Ada's
   private space, Ada adds Ben without a question, and Ben sees "Not shown to
   you" for that pattern and for its rows on another page, and reads the rest;
   an agent with a public limit gets nothing; a second save of equal text keeps
   the label; two worlds that differ in one word of restricted text give equal
   bytes to Ben in source, plan, description, rows, compiler message, receipt,
   history, search and the result of a call, and equal lines in the server's
   log. _A person notices:_ an agent repairs a pattern without a press. +1,500
   −250.
9. **Drafts and "Update for Family".** The branch of one author
   (`directory/branch.rs`) and the control, a declared release (plan 3, change
   4). The press binds the digest of the source, the revision it replaces and
   the readers. What the agent read comes from the harness's record of the run.
   A release that the agent states takes the place of the press. The person's
   clause for an agent without a limit starts here. _Tests:_ `branch.rs`,
   `runtime/shell`: the press installs for all; after a change of source or
   readers it asks again; another owner, their agent and Ben neither see nor
   release the draft; an agent that states its reason installs without a
   question, the history says that Ada's agent released it, and only Ada reads
   the reason. _A person notices:_ the question. +700 −100.
10. **Publishing and following, and a release beside an invitation.** Item 6,
    and the offer in item 5. `follow/exchange.rs` asks `readable_revision` for
    the person who recorded the follow. The control that invites somebody can
    offer the release of change 9. It is an act of its own beside the signed act
    of plan 10, and a person can invite without it. _Tests:_
    `space_admin_wire.rs`, `exec/tests/follow/`: Ada invites Ben and accepts the
    offer, and Ben opens the pattern; without it Ben is in the space, and after
    a later release Ben reads the pattern and its old rows, of which none was
    written again; an owner who is also a member of the source installs a
    release for members in a space with another reader, and that reader sees
    "Not shown to you"; an owner who is no member of the source gets the answer
    for a pattern without releases; an update that would close a pattern for its
    reader is not installed. When change 5 of plan 16 has landed, the same with
    Ben in a group. _A person notices:_ one more line when they invite. +450
    −100.
11. **A restored value keeps its author.** `Action::Restore` keeps the recorded
    evidence, joins today's limits as now, and tests that evidence against
    today's requirements. A row that does not meet them, or a statement that
    only its issuer may write (DATA-57), stays as it is and is listed in
    `RecoveryReport` and `UndoReport`; the rest is restored. `Input::author`
    goes. _Tests:_ `store/tests/history.rs`, `exec/tests/space_admin.rs`: Ada
    restores a chat, and Ben's messages are Ben's; one entry that fails is
    named; a person who may not restore changes nothing; a value that never had
    an author gets none. _A person notices:_ restoring works for a chat. +250
    −150.

**Order.** 1 to 5, 7, 11 and the first part of 6 need nothing and can run at the
same time; 7 follows labs#11075. The second part of 6 needs plan 7, change 3. 8
needs 7, `Space(S)` of plan 2, change 1 of plan 3, changes 1 and 2 of plan 8,
and the CFC text. 9 needs 8 and plan 8, change 9. 10 needs 9 and plan 10, change
2.

## Stored data and running clients

- A revision without a stored label is `Unknown`. No rewrite.
- `release_succession`, the column `plan_history.statement` and
  `Mutation::Succession` stay readable in files and logs and are ignored.

## Cost

Change 8 adds one label check to each delivery of a plan. A save of a restricted
revision gets one check for each person who can open the pattern. A row that
such a revision writes gets one clause, with one lookup for each reader and
revision, and other rows get nothing. Measure the time and processor time to
load a room with 200 lineages, and to save in a space with 1,000 members.

## Risks

- **Text of a plan leaves by a way that change 8 forgot.** Add each new way to
  its test with two worlds.
- **Equal text with two labels.** A cache by hash must not answer for a revision
  that the viewer may not read. The server calls `readable_revision` first.
- **A handler writes a row without the clause.** Then a row can tell Ben what
  Ada's agent read. The kernel adds the clause for the running plan, and not the
  code that writes. The test with two worlds covers rows.
- **An agent that states no limit** needs a press or a statement in a shared
  space from change 9 on. The harness and `cf` state the space as the limit for
  work in it.

## Specification

- CFC §18.6.2 and a new section "Stored program text", before change 8. It
  states the clause that names a revision, and when it counts as satisfied.
  LIFE-19 and LIFE-24 change with 11; ask there whether kept evidence needs a
  ruling.
- Withdrawn: LABEL-97, CLIENT-70, FOLLOW-37, SHARE-16, D41, and the trust
  statements in PLAN-59. FOLLOW-36, 38, 56 to 58 and D42 keep what data can
  name: the handlers of a field and the verbs of a delegation.
- Without a setting: LABEL-92, LABEL-112, SPACE-10, SHARE-4, SHARE-14, CALL-15.
- Source: LABEL-96, LIFE-59, FOLLOW-7, and three new LABEL requirements. The
  number LABEL-112 in the text of the rulings is taken. LIFE-72 stays.
- `EXPERIMENTAL_OPTIONS.md`, `cf.md`, `server/README.md` and module 16.
