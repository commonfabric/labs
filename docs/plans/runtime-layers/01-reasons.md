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

## Today

Paths are in `runtime/core/` unless they start with `runtime/`; `event.rs`,
`demand.rs` and `event/` are in `server/src/directory/application/`.

### Who says `policy`

`Reason::new` in `store/src/schema/outcome.rs` accepts every `ReasonClass`.
`ReasonClass::Policy` is on about 110 lines of production code.

| What it means | Lines | Where |
| --- | --- | --- |
| A label could not be stored, joined or found, or an internal value is missing | 62 | `event.rs` 38, `event/issues.rs` 7, `demand.rs` 6, `event/calls.rs` 4, five other files 7 |
| **A label or evidence decided** | **21** | `event.rs` 5, `demand.rs` 4, `exec/src/runtime/invocation.rs` 3, `directory/admin.rs` 2, seven other files 7 |
| Another reason was there and was discarded | 16 | `event/issues.rs` 5, `event.rs` 4, `exec_core.rs` 3, four other files 4 |

Many more arrive through `From<Refusal> for ReasonClass`, which turns `Refused`
into `Policy`. The engine uses `Refusal::Refused` on 406 lines, and 141 of them
replace a `KernelFault`, which is a full table or an unknown label and not a
decision.

### How a reason reaches the person

| Step | What is lost |
| --- | --- |
| A verb that runs in another pattern of the same event (`event.rs`, after `verb_access`) | `.map_err(\|_\| Policy)` discards the inner result, so "Enter a title" is lost |
| A call into another space (`Answer` in `event/calls.rs`, XSPACE-69) | The text is discarded by design, the class stays |
| The browser core (`exec/src/client/mod.rs`, `Change::Refused { event }`) | It has no reason. `abi/browser-codec.ts` writes `policy` for tag 8. A refused subscription uses the same command without an event, so the page then speaks of an action |
| `refusalMessage` in `runtime/lib-shell/src/row/mount.ts` | Nothing. It shows a handler's text, and one sentence for each other class |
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

Only the kernel creates a `Denied` (`kernel/src/denied.rs`), and only a `Denied`
gives a reason `label`. `check_read`, `check_write` and `check_evidence` of
`LabelDictionary` answer `Allowed` or `Refused(Denied)`, or a `KernelFault` if
the kernel cannot decide. Nothing calls them yet. Plan 2 adds the answer
`Unknown` with the space to ask.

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

`policy` becomes `label`.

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

**1b. The log states the reasons `role`, `session` and `unsupported`.** The
answer to an event has these classes. The log keeps `policy` in their place
(`ReasonClass::recorded` in `store/src/schema/outcome.rs`), because a server
that does not know a class in the log does not open the space. If a new release
does not start, the release before it runs again on the same data. So this
change waits until a release that reads the three classes has run on every
deployment, Watershed too. It changes what these records state: the
verdict of an event in the table `events` and in the batch log, an event on a
branch, the verdict of a merged event, a rule's event in `rule_queue`, and the
receipt of a call into another space that is not settled. Old records keep
`policy`. A delegation that the Home refuses because it would last too long gets
the reason `budget` with a limit of its own. That limit is a new word in the log
as well. *Removed:* `ReasonClass::recorded`, `EventOutcome::recorded`, and the
guess about lifetimes in `cf/src/space.rs`. *Tests:* `store/tests/sequencer.rs`
and `history.rs` (the log has the class of the answer),
`server/tests/space_admin_wire.rs` (an event that is sent again after a restart
gets the same reason), `server/tests/delegations.rs`. *A person notices:* the
same reason when a device repeats an event. +90 −110. Depends on the release.

**2. A page says why it did not open, and an action why it failed.** In the
browser core, `Change::Refused` carries a reason and is used for events only;
`Change::Ended` is for a refused subscription. The driver passes `not-found` on:
"This page does not exist, or you cannot open it." An embedded place shows the
same words. *Removed:* the literal `policy` in `abi/browser-codec.ts` and
`abi/src/browser/server.rs`, and the text "Pattern subscription refused".
*Tests:* `runtime/client/test/host.test.ts` (a refused window shows no message
about an action), `runtime/shell/test/row-shell.test.ts`,
`runtime/client/src/driver/driver.test.ts`. +270 −120. Depends on nothing.

**3. Only the kernel can say `label`.** Split `Refusal::Refused`, change the
return types, and convert the last two groups. A stored `PatternRef` that can no
longer be used becomes `not-found` if its pattern or a bound instance is gone,
and `invalid` if an input or a contract does not fit (`capture` in
`compose.rs`). If the server could not read its store for it, that is a fault. A
verb that runs in another pattern of the same event returns its `Disposition` as
it is, because it was made for the same person. The test of the declared writers
(`writer_allowed` in `exec/src/runtime/machine/state.rs`) becomes a fourth check
of the kernel, so that it gives a `Denied` too. Two results of a handler
(`exec/src/runtime/invocation.rs`) change as well. A computation that fails in
it, such as a division by zero or `BigInt("12a")`, ends as `Fault` today, and
the page shows nothing. It gets the reason `handler`, and the page says that the
pattern failed. `is_computation` already tells it from a fault of the server. A
read that is refused (`RunFault::ReadRefused`) says "not found" today, whatever
the cause. It says `label`, `evidence` or `unsupported`. Only a row that the
person may not know about stays `not-found`. `Answer`, for a call into another
space, carries the `Reason` with its label. *Removed:* `From<Refusal> for ReasonClass`,
`Reason::new`, `RefusalReason::class`, and `cfc::Cause` where `Denied` says the
same. `cfc::Access` is another type than the kernel's: it is renamed to
`Stored`, or becomes part of `Read` of plan 4. *Tests:*
`exec/tests/execution/handler_admission.rs`; `server/tests/engine_verb_routing.rs`
(the text of an inner `throw` reaches the person, or `Undisclosed` if that text
is private to somebody else). *A person notices:* "Enter a title". First `exec`,
then the server. Both depend on 1. +1,150 −1,100.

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

A value of another server that is still on its way, or whose server does not
answer, also withholds only itself: it reads `Syncing`. Today it ends the page
with `not-found`, and the next page of the same person shows it. *Tests:* the
exceptions for 1.5 in `server/tests/places.rs`, and `Stage::late` in
`support/places.rs`, go.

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

**7. An undo looks up the version that each row uses.** Built (LIFE-100). A row
has the declarations of the plan that its own instance runs
(`store/src/history/declarations.rs`), so "Undo" works on the instances that a
page creates and, after an update of them, in the rest of the space. A branch
opens them and takes their events. A value whose declared label names the
current person can be undone and shown on a branch. The undo leaves its readers
as they were. On a branch, a value that is declared for somebody else withholds
only itself, as on the main line. Not built: labels that name the people of an
input, and an event on a branch that creates an instance, which is refused as
`policy`.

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

**9. An input, a role and a row opened by its address withhold only
themselves.** Change 5 does this for a value that an input links to. Three cases
are left:

- _An input names an instance or a verb that the person may not follow._ Today
  the whole page is refused, also if it never shows that input (`readable` in
  `server/src/directory/application/inputs.rs` and in
  `server/src/exec_core/install.rs`). The input becomes a marked value with its
  reason, as plan 5 has it under Target.
- _A role that nobody has._ While no baker is named, a declaration with
  `UserRole<"baker">` closes the page for everybody, also where it says
  `AnyOf<[UserRole<"baker">, Me]>` (`resolve_roles` in `inputs.rs`, `readers` in
  `exec/src/cfc/mod.rs`). With this change, a role without people adds no reader
  to its clause, and the other alternatives stay: in the second declaration each
  person reads their own value. A clause without any reader admits nobody
  (`can_access` in `kernel/src/decisions/mod.rs` decides so already), and
  withholds that value alone. No code may drop such a clause, because a label
  without clauses is public.
- _A row that is opened by its address_ reads "not found" if one field of it is
  private, or if a policy names readers through an input (`describe/space.rs`,
  `RowAccess::effective` in `exec_core.rs`). It opens, and the field says "Not
  shown to you". A row that the person may not know about stays "not found".

_Tests:_ `server/tests/describe_read.rs`, `exec/tests/execution/row_labels.rs`:
each case with two people; with an empty role list, nobody reads the value of
the first declaration, and Ana reads hers of the second and not Ben's, in
memory, after a restart and on another server. _A person notices:_ a new bakery
opens before its baker is named. +300 −200. Depends on 5 and 6.

**10. A component says that a value is withheld.** After change 5 the property
of a component stays at its default. So an input or a chart looks empty, and a
person who may write there replaces a value without knowing that there is one.
The renderer sets a common property `withheld` on the element, and `runtime/ui`
draws "Not shown to you" in the place of the value. A field that the person may
write stays open, with "Not shown to you. What you type replaces it." An
attribute that nobody sees, such as a class, stays at its default. _Tests:_
`runtime/client/test/renderer.test.ts` and, in the browser, `cf-input`,
`cf-select`, `cf-checkbox` and a chart, with a value, without one and with a
withheld one. _A person notices:_ that a field is not empty. +250 −20. Depends
on 5.

**11. Files and the shell say what happened.** _Files_ (`runtime/fuse/`): one
refused view closes the whole space until the mount connects again (`#deny` in
`row-mount/vfs.ts`), and `row-mount/peer.ts` ignores the reason. Only the
directory of that view gives an error, the one that belongs to the reason, and
it opens when the view does. The test in `row-mount.test.ts` that expects the
closed space changes. _Shell_ (`runtime/shell/src/row/`): "History unavailable",
"Upgrade refused", "Creation refused" and "Invitation unavailable" stand for
every cause (`history-scrubber.ts`, `panels.ts`, `join-link.ts`). They use the
sentences of `refusalMessage`. The dialog for an update names patterns and
fields, and not identifiers (`update-controller.ts`). _A person notices:_ the
other files of a space stay. +250 −150. Depends on 2.

Plan 2 needs 5 before it stores a private field in a shared row.

## Stored data and running clients

- The log, the receipts and `error` of a rule's call store the class by name.
  Read `policy` in the log as `label` without detail. From before 1b it can also
  stand for `role`, `session` or `unsupported`. 46 assertions in 5 files
  of `patterns/` expect `.refused("policy")`. They change in 3.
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

- CALL-14: `label` in place of `policy`, only for a decision of the kernel.
  LABEL-88: the field and the two labels. XSPACE-69: text and detail of a
  refusal go to the caller with their label.
- VIEW-83: a guard's answer about a refused value has the label of the value's
  place and can be read only by the viewer it was computed for. VIEW-79,
  VIEW-82: the row mode applies only if the refused value decided about the row,
  its place or an aggregate. LANG-92: a position whose value was refused shows
  "Not shown to you", also in a component (10).
- LABEL-39, LABEL-43: the page around a refused list stays. LABEL-44 is
  withdrawn (plan 13).
- CFC §8.17.2 needs one sentence: "`fail` refuses the output that is computed
  from the set. A page that contains the output shows that it is withheld, which
  is the one bit that the refusal reveals for each read, and delivers its other
  outputs."
