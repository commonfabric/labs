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

### How a reason reaches the person

A verb in another pattern of the same event returns its disposition to the
same person. A call into another space carries the reason and the label of
its detail (XSPACE-69). The browser core carries the reason of an action
in tag 8 and the number of a refused subscription in tag 16. The shell,
the command line, files and the agent harness each present the reason.

### What one refused value ends

| Place | Function | What ends |
| --- | --- | --- |
| A readable row with one private field | `pack_output` in `exec/src/client/views.rs` | The page. Only links and titles are withheld alone, by `withheld()` |
| A strict list with a row whose existence is private, or a lookup or total over it | `Read::scan`, `observe` and `query` in `exec/src/eval/query.rs` | The list, then the page, because `views::walk` and `Builder::visit` pass the error on with `?` |
| An embedded pattern | `exec_core/mounts.rs` | An instance that is shown by a reference: only its place, which says "This page does not exist, or you cannot open it." and no reason. A lookup or input that only a part declares: that part stays empty. Every other failure of a sub-pattern: only its place, with the same text. A limit that the parts reach together in the browser: the page |
| A page that opens, or an open page | `Demand::release_with`, `Peer::refuse_bound`; `Reset` in `server/src/exec_core.rs` | A missing or inaccessible page gives `NotFound`. The driver says "This page does not exist, or you cannot open it." A server limit gives `Budget` with the limit and its value when the viewer may know them. |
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

Only the kernel creates a `Denied`, and only a `Denied` gives a new refusal
the reason `label`. A client receives a `ReceivedReason`. The log can restore
a reason when the caller repeats a request. Plan 2 adds the answer `Unknown`
with the space to ask.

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
place, as a sub-pattern does, and its fixed text goes. *Removed:*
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
input, and an event on a branch that creates an instance, sends to another
instance or stores a new reference to a pattern. These acts are refused
with `unsupported` and the case `branch`.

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

Plan 2 needs 5 before it stores a private field in a shared row.

## Stored data and running clients

- The log, the receipts and `error` of a rule's call store the class by name.
  A `policy` in the log reads as `label`. Until 1b the log also keeps this
  name for `role`, `session` and `unsupported`.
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
- Watch the count of faults in the log for a missing label or plan.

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
