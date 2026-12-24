# A refusal says what happened, and a withheld value withholds only itself

A person reads "You were signed out" or "Enter a title" where they now read
about a policy. When they may not read one value, one place on the page says
"Not shown to you" and the rest stays. This carries out statements 3 and 11 of
the [guide](../../development/runtime-layers.md) and "What a refusal may say".

**Assumes:**

- Decided by the owner, as the easiest form that says what happened: a list with
  a row whose existence the person may not know, and without `skip`, shows one
  line "Not shown to you" in the place of the list. A pattern that keeps such
  rows in a shared list has to declare `skip`. Otherwise one member's private
  row blanks the list for the others, and `cf test` says so (plan 13).
- A missing role is a reason of its own. If not, `Role` becomes a case of
  `Label`, and only the names change.

## Today

Paths are in `runtime/core/` unless they start with `runtime/`; `event.rs`,
`demand.rs` and `event/` are in `server/src/directory/application/`.

### Who says `policy`

`Reason::new` in `store/src/schema/outcome.rs` accepts every `ReasonClass`.
`ReasonClass::Policy` is on 212 lines of production code.

| What it means | Lines | Where |
| --- | --- | --- |
| A label could not be stored, joined or found, or an internal value is missing | 62 | `event.rs` 38, `event/issues.rs` 7, `demand.rs` 6, `event/calls.rs` 4, five other files 7 |
| Role, ownership, or an owner's approval | 31 | `exec/src/space_instance/admin.rs` 9, `event.rs` 6, twelve other files 16 |
| The combination is not built: branch, embedded or foreign target, file, tab value | 29 | `event.rs` 15, `event/calls.rs` 4, `demand.rs` 2, seven other files 8 |
| **A label or evidence decided** | **21** | `event.rs` 5, `demand.rs` 4, `exec/src/runtime/invocation.rs` 3, `directory/admin.rs` 2, seven other files 7 |
| Checks for one pattern: the agent queue and proposals | 18 | `connectors/harness.rs` 12, `event.rs` 4, `event/calls.rs` 2 |
| The session ended, or its delegation does not cover the act | 16 | `event.rs` 5, `event/calls.rs` 2, `session/chain.rs` 2, seven other files 7 |
| Another reason was there and was discarded | 16 | `event/issues.rs` 5, `event.rs` 4, `exec_core.rs` 3, four other files 4 |
| The request is malformed or out of date 8, an agent asks for an act that needs a press 6, no service is configured 1, no construction 4 | 19 | `event.rs` 6, `receipts.rs` 3, `session/socket.rs` 2, eight other files 8 |

Many more arrive through `From<Refusal> for ReasonClass`, which turns `Refused`
into `Policy`. The engine uses `Refusal::Refused` on 406 lines, and 141 of them
replace a `KernelFault`, which is a full table or an unknown label and not a
decision. `session/socket.rs` recognizes the end of a session by comparing a
refusal with `Policy`.

### How a reason reaches the person

| Step | What is lost |
| --- | --- |
| A verb that runs in another pattern of the same event (`event.rs`, after `verb_access`) | `.map_err(\|_\| Policy)` discards the inner result, so "Enter a title" is lost |
| A call into another space (`Answer` in `event/calls.rs`, XSPACE-69) | The text is discarded by design, the class stays |
| The browser core (`exec/src/client/mod.rs`, `Change::Refused { event }`) | It has no reason. `abi/browser-codec.ts` writes `policy` for tag 8. A refused subscription uses the same command without an event, so the page then speaks of an action |
| `refusalMessage` in `runtime/lib-shell/src/row/mount.ts` | Shows a handler's text and one sentence for `policy`. Other classes show their identifier |
| Command line (`cf/src/main.rs`), files (`runtime/fuse/row-mount/vfs.ts`), agent harness (`harness/fabric/src/events.rs`) | Nothing. Each has a list of the classes: exit statuses, error numbers; the model gets class and detail. There is no MCP code |

### What one refused value ends

| Place | Function | What ends |
| --- | --- | --- |
| A readable row with one private field | `pack_output` in `exec/src/client/views.rs` | The page. Only links and titles are withheld alone, by `withheld()` |
| A strict list with a row whose existence is private, or a lookup or total over it | `Read::scan`, `observe` and `query` in `exec/src/eval/query.rs` | The list, then the page, because `views::walk` and `Builder::visit` pass the error on with `?` |
| An embedded pattern | `exec_core/mounts.rs` | An instance that is shown by a reference: only its place, which says "This item is not available." and no reason. The same holds for a sub-pattern past the limit of XSPACE-59. A lookup or input that only a part declares: that part. Every other failure of a sub-pattern: the page around it |
| A page that opens, or an open page | `Demand::release_with`, `Peer::refuse_bound`; `Reset` in `server/src/exec_core.rs` | The page, or its rows. The answer is `NotFound`; `runtime/client/src/driver/engine.ts` ignores the code and says "Pattern subscription refused" |
| An event | `Evaluator::invoke` in `exec/src/runtime/invocation.rs` | The event, also when the unreadable input is never used. Plan 5 changes that |

In `skip` mode the page leaves the row out, also if the person knows of it and
only one field is private. Parts of the solution exist. A field of a view can
hold a reason in place of a value, on the wire as well (`Field::reason`,
VIEW-79). `isolate` in `exec/src/runtime/machine/isolation.rs` ends one
expression and keeps the others, but only for `Error` (`Datum::failed`). Such a
place shows nothing (LANG-92).

`isRefused` works for a wish, a role and a value of another instance, and not
for a stored field. VIEW-83 gives the answer the label of the value it asks
about, and then the page that asks could not use it. The engine gives it only
the label of the reference (`members.rs` in `server/src/exec_core/composition/`,
`server/src/directory/remote.rs`), so a stored answer reaches everybody who may
read the reference.

## Target

Only the kernel creates a `Denied`, and only a `Denied` gives a reason `label`:

```rust
// kernel/src/decisions/denied.rs. Private fields, not Clone. The checks are
// methods of LabelDictionary, each with &mut self.
pub struct Denied { check: Check, value: LabelId, required: Option<LabelId> }
pub enum Check { Readers, Writers, Integrity }
pub enum Access { Allowed, Refused(Denied), Unknown([u8; 32]) } // Unknown: ask that space
type Checked = Result<Access, KernelFault>;
fn check_read(who: &Clearance, value: &TimedLabel) -> Checked;
fn check_write(value: &TimedLabel, field: &TimedLabel) -> Checked;
fn check_evidence(floor: &Clearance, value: &TimedLabel) -> Checked;
```

`Refusal` gets `Denied(Denied)` and `Fault(Internal)` in place of `Refused`, and
is no longer `Copy`. `Internal` is a `KernelFault` or the name of a missing
part. `From<KernelFault>` replaces the 141 conversions; the other 265 lines need
reading. A fault becomes `Disposition::Fault`, with its cause in the server's
log.

`Reason` stays in `store`, which already depends on `kernel`. Each class has one
constructor. `Reason::label(Denied, Option<LabelDetail>)` consumes the `Denied`.
Functions that return `Result<_, ReasonClass>` return `Reason`.
`Reason::restored`, `pub(crate)`, reads one from the log to answer a repeated
request, never for a new receipt. A client decodes a message into
`ReceivedReason`, which cannot be put into a receipt.

New classes: `role` (with the role that is needed), `session` (`ended`, or
`scope` if the delegation does not cover the act) and `unsupported` (an entry of
a closed list, which names the plan item that builds or removes it). `policy`
becomes `label`.

**What a refusal names.** For a write: the field, the readers that it declares,
and the limits of the value that do not fit. The two labels are sent only if the
person may read the value and what led to the write (CALL-15, LABEL-88).
Otherwise the reason has no detail, or the receipt is `Undisclosed`, as now. For
a read, nothing is named, neither readers nor author.

**What a refused read leaves behind.**

```rust
// exec/src/cfc/mod.rs. The label is `place` joined with User(viewer).
fn withheld(place: &TimedLabel, viewer: &Session, labels: &mut LabelDictionary)
    -> Result<Datum, KernelFault>;   // Value::Reason(Refused)
```

`place` is the label of the row or reference where the value would stand. The
label of the value is neither joined nor sent. `isRefused` needs no other rule:
the page of this person may branch on the answer. Stored, counted, sent to a
handler or given to an agent, it is readable only by this person, and a field
that declares other readers refuses it.

## Changes

**1. New reasons for what is not a label.** Add the three classes to
`ReasonClass`, `write_reason`, `read_reason`,
`runtime/client/src/protocol/outcome.ts`, `cf/src/main.rs` (exit statuses 30 to
32), `vfs.ts`, `.refused()` in `compiler/src/pattern_test/steps.rs`, and the
separate role check of `cf test` in `workloads/src/pattern_test/execution.rs`.
Convert the groups role, session, not built, no service, malformed and agent,
and the comparisons in `socket.rs`. The checks for one pattern become
`unsupported`, with an entry that names plans 6 and 7. So does a new instance
whose tables the space cannot hold (`Child::fits` in `compose.rs`), with an
entry of its own: no plan changes the tables yet. `refusalMessage` gets one
sentence for each class. *Removed:* the guess about lifetimes in
`cf/src/space.rs`. *Tests:* `server/tests/delegations.rs`, `sessions.rs` (after
the end an event says `session`, and waiting events are answered),
`space_admin_wire.rs` (a writer reads `role`, a stranger `not-found`),
`runtime/lib-shell/test/row-shell.test.ts`. *A person notices:* "You were signed
out. Sign in to continue." +470 −260. Depends on nothing.

**2. A page says why it did not open, and an action why it failed.** In the
browser core, `Change::Refused` carries a reason and is used for events only;
`Change::Ended` is for a refused subscription. The driver passes `not-found` on:
"This page does not exist, or you cannot open it." An embedded place shows the
same words. *Removed:* the literal `policy` in `abi/browser-codec.ts` and
`abi/src/browser/server.rs`, and the text "Pattern subscription refused".
*Tests:* `runtime/client/test/host.test.ts` (a refused window shows no message
about an action), `runtime/shell/test/row-shell.test.ts`,
`runtime/client/src/driver/driver.test.ts`. +270 −120. Depends on 1.

**3. Only the kernel can say `label`.** Add `Denied`, split `Refusal::Refused`,
change the return types, and convert the last two groups. A verb that runs in
another pattern of the same event returns its `Disposition` as it is, because it
was made for the same person. `Answer`, for a call into another space, carries
the `Reason` with its label. *Removed:* `From<Refusal> for ReasonClass`,
`Reason::new`, `RefusalReason::class`, and `cfc::Cause` where `Denied` says the
same. `cfc::Access` is another type than the kernel's: it is renamed to
`Stored`, or becomes part of `Read` of plan 4. *Tests:* in `kernel`, each check
against its boolean form on the existing vectors;
`exec/tests/execution/handler_admission.rs`;
`server/tests/engine_verb_routing.rs` (the text of an inner `throw` reaches the
person, or `Undisclosed` if that text is private to somebody else). *A person
notices:* "Enter a title". The first commit (1.3a in the overview) adds `Denied`
and the three checks to the kernel, with no caller, and depends on nothing.
Change 1 of plan 2 (`Access::Unknown`) and change 2a of plan 6 need only this
commit. Then `exec`, then the server, which depend on 1. +1,200 −1,100.

**4. A write that is refused says why.** `Machine::admit`
(`exec/src/runtime/machine/state.rs`) has the field and both labels, and fills
`LabelDetail`. Its wire format exists as `PolicyDetail`, which nothing
constructs. The receipt needs a second dictionary entry. The shell writes:
"“Price” can be read only by you, and this list shows it to Family." *Tests:*
`abi/tests/outcomes.rs`, `server/tests/outcomes_query.rs` (a sender who may not
read what led to the write gets no detail, and a second person who asks for the
receipt gets nothing). +300 −80. Depends on 3.

**5. A withheld field withholds only itself.** Where a view reads a stored field
(`Read::row_fields` in `exec/src/eval/query.rs`, `read_stored_field` in
`exec/src/runtime/machine/state.rs`), a value that the person may not read
becomes `cfc::withheld`, before its label is observed, and whether it is
present, absent or failed. So does a value in `pack_output` that the display may
not show, and a refused member in `members.rs` and `remote.rs`. `Datum::failed`
includes `Refused`, so `isolate` ends one expression. The row's own label still
decides about the row, and a `skip` scan then keeps it. A filter that needs the
field withholds the row (VIEW-82). In a text position `Builder::node` keeps
`Refused` and the renderer draws "Not shown to you"; attributes and component
properties stay at their default. With `isRefused` a pattern draws its own text.
*Removed:* `withheld()` for links and titles in `pack_output`, and
`Frame::releasing` (`exec/src/subs/mod.rs`), which withholds the page for one
refused value. *Tests:* `exec/tests/execution/row_labels.rs`,
`server/tests/describe_read.rs`, `runtime/shell/test/row-assets.test.ts`:

- A list with one private price. The owner sees it. The other person sees the
  row and the mark, and gets equal bytes for two prices, no price and an error.
- A view computes `isRefused(price)`, a count of it over the list, and
  `isRefused(card.title)`. Only this person's page receives them. A handler that
  needs the price itself does not run (VIEW-84). The change of plan 3 that uses
  provenance adds the test that a handler which receives them can store them
  only for this person. Until then an argument of a click loses its limits, as
  today.
- Two people who both may not read a price do not share a computed result. Two
  stores that differ only in a hidden value that chose between a public and a
  private price send equal bytes.

*A person notices:* the shopping list opens. +450 −150. Depends on nothing.

**6. A withheld list, total or embedded pattern withholds only its place.**
`views::Output` gets `withheld: bool`. The callback of `views::walk` returns
`Withheld` as an ordinary answer, and all four callers use it (`window.rs`,
`mounts.rs` and `projection.rs` in `server/src/exec_core/`,
`exec/src/client/member.rs`). A refused nested query ends one expression,
through `cfc::withheld`. Lists, regions and embedded patterns draw the mark,
with no label, count or cause. An embedded instance already loses only its
place, and its fixed text goes. *Removed:* the option `onUnavailable` in
`runtime/client/src/render/renderer.ts`, which no host sets, and
`UnavailableProjection` where the cause is a label. *Tests:*
`exec/tests/execution/row_events.rs`, `runtime/client/test/renderer.test.ts` and
`server/tests/support/instance_bindings.rs`: a second list stays; adding and
removing the private row changes the mark and nothing else; a member's `PerUser`
row leaves the list of another member whole. +600 −300. Depends on 5.

**7. An undo looks up the version that each row uses.** `Policy::load` in
`store/src/history/policy.rs` collects the declarations of every pattern in the
space, by lineage, for each undo, merge, event on a branch and restore. A part
from the same source as an installed pattern shares its lineage, and `load` uses
the installed version. A lineage without an installation of its own, for example
of a card that a list creates from another pattern, has no current version, so
`load` reads every version that the space keeps. If two of them declare a
relation differently, it fails with `AmbiguousPlan` for the whole space. After
labs#11040, a row of such a lineage is also refused as `unavailable` if one
version can no longer be read. Instead, a row uses the declarations of the plan
that its own instance runs, and `load` reads only the plans of the instances
that the undo touches. This comes from reading the code, and the first test says
how often it happens. *Tests,* first through the server: a list creates cards,
once from its own source and once from a pattern of another lineage, an update
adds a field to the card, and then somebody undoes something unrelated. In
`store/tests/`: an undo of a card and one of an unrelated row, with an old
version that cannot be read; two cards on two versions in one undo; a change
that a declaration of the row's own version forbids is still refused. *A person
notices:* after an update of the cards, "Undo" still works. +200 −60. Depends on
labs#11040.

**8. Later: a version that cannot be read takes only its own pattern from a
branch.** Opening a branch replays its events in order. If one of them saved a
version that the server can no longer read (`decode_branch_installation` in
`exec/src/space_instance/admin.rs`), the whole branch is unavailable. The branch
marks that pattern instead. It leaves out the events that ran on that version,
and each later event that read a row which one of these wrote, and lists what it
left out. A merge of the branch waits until a build of the server reads the
version. *Tests:* another pattern on the branch opens and takes an event; an
event that read a left-out row is on the list; with a build that reads the
version, all events are back in their order. *A person notices:* on a branch
where they tried a change, the other pages still open. +350. Depends on
labs#11040.

Plan 2 needs 5 before it stores a private field in a shared row.

## Stored data and running clients

- The log, the receipts and `error` of a rule's call store the class by name.
  Read `policy` in the log as `label` without detail. 138 assertions in 45 files
  of `patterns/` expect `.refused("policy")`. They change in 1 or 3.
- An open page reads an unknown class as `unavailable`. 6 changes the encoding
  of a view, so the server requires a new name in `Features`
  (`protocol/src/lifecycle.rs`), and open pages have to be loaded again.

## Cost

5 adds one memoized check for each field that a view reads, and a page that was
refused early is computed to the end. Measure the size of the browser core, and
with 1,000 rows, one of them private, the first view, an update and one event.

## Risks

- The mark must say no more than that the label excludes the person. Readers do
  not depend on hidden data: `roles_with_references` in `inputs.rs` accepts only
  a roster that everyone may read, and a value that a hidden value chose has
  that limit on every branch. The last test of 5 covers this.
- After 3, watch the server's count of faults, which were counted as refusals.

## Specification

- CALL-14: the new classes, and `label` in place of `policy`, only for a
  decision of the kernel. LABEL-88: the field and the two labels. XSPACE-69:
  text and detail of a refusal go to the caller with their label.
- VIEW-83: a guard's answer about a refused value has the label of the value's
  place and can be read only by the viewer it was computed for. VIEW-79,
  VIEW-82: the row mode applies only if the refused value decided about the row,
  its place or an aggregate. LANG-92: a position whose value was refused shows
  "Not shown to you".
- LABEL-39, LABEL-43: the page around a refused list stays. LABEL-85, by which a
  row that the viewer may not know of causes no refusal, holds only where the
  collection declares `skip`, and has to say so. LABEL-44 is withdrawn (plan
  13).
- CFC §8.17.2 needs one sentence: "`fail` refuses the output that is computed
  from the set. A page that contains the output shows that it is withheld, which
  is the one bit that the refusal reveals for each read, and delivers its other
  outputs."
