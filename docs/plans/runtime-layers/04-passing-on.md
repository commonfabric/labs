# A value keeps its author until something computes a new value

A person who pins, quotes, sorts or embeds a text still sees who wrote it. A
pattern that moves a text never makes somebody else its author. What a person
types or pastes is their own. The engine gets two operations on labels, "pass
on" and "compute", with one implementation each, and one function each for the
label of a read and of a write. This carries out statements 1, 2, 7 and 12 of
the guide.

**Assumes:**

- Passing on keeps all evidence about the value and adds only the limits of what
  chose it (CFC §3.1.6.2, §8.2, §8.4.3, §8.9.2 `taintPc`, §8.17.6).
- Decided by the owner: a field that asks for the words of the person who acts
  refuses somebody else's text that code moved there unchanged
  ([Specification](#specification)). Text that a person pasted is their own.

## Today

`LabelDictionary` in `runtime/core/kernel/src/dictionary.rs` has the operations:

- `join_ids` joins readers and keeps only `PolicyCertified`, if both sides have
  it. It drops an author even when both labels are equal.
- `observe` joins readers and keeps the integrity of the value. `declare` is the
  same for a label that comes from the plan. They differ for `TransformedBy`.

All take and return `TimedLabel`, so each call site decides again whether it
passes a value on. Paths below are in `runtime/core/`; "keeps" and "drops" refer
to who wrote the value.

| Where | Function | Integrity | Should be |
| --- | --- | --- | --- |
| `exec/src/runtime/machine.rs` | `operation_label` | drops | compute |
| | `passed`, `with_branch`, `select`, `datum`; `transfer` | keep; drops for a mutable local | pass on |
| `exec/src/runtime/machine/state.rs` | `read_field` with `overwrite_label` | keeps, own code | pass on |
| | `write_field`, `create_row`, `join_write` | drops; `passed_authorship` adds the author back for `EventOrigin::Engine`, `copied_integrity` certificates if the handler has only field reads and writes | pass on |
| `operations.rs`, `collaborative.rs` in the same folder | `Issue`, the event of a rule; `stage_editor`, a live edit | drops | pass on; compute |
| `exec/src/cfc/mod.rs`, `exec/src/sources/mod.rs`, `exec/src/eval/mod.rs` | `project_field`, `project_label`; `observe`; `input`, `list_input` | keeps | read |
| `exec/src/runtime/collaborative.rs`, `exec/src/members/interface.rs` | `project_text`; row check, `reproject` | drops | read |
| `exec/src/instances/query.rs`, `exec/src/rules/trigger.rs`, `server/src/exec_core.rs` | the row loop; `row_label`; `RowAccess::effective` | differs, own code | read |
| `exec/src/eval/query.rs` | `depend`, `share`, `observe` | limits only | observation |
| | `guarded_parameter` | drops | pass on |
| `exec/src/eval/query/aggregate.rs`, `exec/src/eval/member.rs` | `Min`, `Max`, `canonical_distinct`; `translate`, `Selection::finish` | drops | pass on |
| `exec/src/eval/query/aggregate.rs`, `exec/src/eval/derived.rs` | `Count`, `Exists`, `Sum`, `Average`; `Group::label` | drops | compute |
| `exec/src/render/composition.rs`, `render/targets.rs`, `client/views.rs`, `client/slots.rs` | unwrapping an optional value | drops | pass on |
| `exec/src/across/mod.rs`, `server/src/exec_core/mounts.rs` | `transfer_observing`; projected members | keeps | pass on |
| `server/src/exec_core/composition/members.rs` | one exported value; redirects; shared text | drops; the first is restored if it is a direct copy of an input | pass on |
| `exec/src/members/mod.rs`, `server/src/exec_core/composition/mod.rs` | `resolve_send` and its copy, the argument of a call; `first_rows` | drops, fields of an argument keep | pass on; write |

Four functions join a value with its parts: `Datum::joined_label`, `joined`
(`client/views.rs`), `result_label` (`client/outcome.rs`) and `disclosure`
(`outbox/native.rs`).

Within one instance, `map`, `filter`, conditions, loops, locals, `Map` lookups
and field access keep the author. What loses or falsifies it:

1. A copy by a person's own event. If the field declares
   `AuthoredByCurrentUser`, `attest` names the person who acts as the author of
   the other person's text. `supplied_label` (`exec/src/client/mod.rs`) names
   the sender for every event argument, also for a text of Ada's.
2. A value or list of another instance, `min`, `max`, `distinct`, and first rows
   of a new instance.
3. A live edit of a shared text. `stage_editor` leaves the whole text without an
   author, even if one person made every edit. A handler replaces the whole text
   (`text_write`) and its label. Neither names a false author. `attest` refuses
   a live edit if the field requires an author.
4. A record or list in one field. The store has one label for the field, and
   `decode` (`exec/src/client/image.rs`) puts it on every part. Ada's quote,
   stored by Bea in a record in a field for one's own words, reads as Bea's.

The compiler follows readers only (`compiler/src/flow.rs`), so lowering a loop
in one pass changes no label. The store computes none, except `Row::index_label`
(`store/src/binding/rows.rs`). `reference/src/plan_exec/` repeats the machine on
purpose, as the interpreter that tests compare with. It changes with it.

## Target

The kernel has a type for "what led to this". A join can extend only this type,
and it cannot be used as the label of a value by accident.

```rust
/// Limits, and certificates that every input has.
pub struct Observed(TimedLabel);

impl LabelDictionary {
    /// Adds an input to what a result depends on.
    pub fn depend(&mut self, on: &mut Observed, input: &TimedLabel);
    /// The label of a new value.
    pub fn computed(&self, from: &Observed) -> TimedLabel;
    /// The label of an unchanged value. With several sources of one equal
    /// value, it keeps the evidence that all of them have.
    pub fn passed_on(&mut self, sources: &[&TimedLabel], by: LedBy<'_>)
        -> TimedLabel;
}
pub enum LedBy<'a> { Data(&'a Observed), Declared(&'a TimedLabel) }
```

`join_ids`, `observe` and `declare` become private to the kernel. A line such as
`value.label = join(value.label, selection)` no longer compiles.

`exec/src/cfc/` owns the two functions for stored data:

- `read(world, plan, address, link, stored, labels) -> Read { value, led_by }`
  joins membership, existence, the reference, a stored text position and the
  declared label, checks the integrity that the field requires, and passes the
  value on.
- `write(value, led_by, attested, labels) -> Datum` passes the value on and adds
  what `attest` states. Plan 2 decides what `led_by` holds.

**Two claims.** `AuthoredBy` in a field that declares `AuthoredByCurrentUser`
says that this person's own event wrote the value, also if the handler computed
it, as with `text + "!"` or a composed message. The mark `cf:direct-event` says
that the person entered this text, apart from white space at its ends, and only
the mark opens a link or can support a command. A page that says that a person wrote exact words goes by the
mark. `may_follow` (`kernel/src/links.rs`) asks for the mark. The harness
worker uses authors only to call a text a quotation (`role` in
`harness/cf-harness/src/worker.rs`), and a command needs a captured
`PromptSlotBound`. One place mixes the two: for a request to an agent,
`direct_event_input` (`exec/src/outbox/native.rs`) finds typed text by the shape
of the code, and `server/src/connectors/harness.rs` records it as `AuthoredBy`.
Change 3 lets it read and pass on the mark.

What does not inherit the author of its inputs:

- a value that an operation computes, also from one input: `+`, `slice`,
  `toLowerCase`, a template, `-0` that `distinct` turns into `0`. Only the field
  that stores it can add a claim, as above;
- a constant that a condition chose, whoever wrote the condition;
- a new list or record. While a function runs, its parts keep theirs. Stored in
  one field, they have the label of the whole (CFC §8.3), which names no author
  if a part has another one. A field of a row keeps the author of a part;
- a shared text, unless every edit has that author. Another edit is computing;
- the choice. "Ada wrote this" does not say that Ada chose it (CFC §8.5.7). If
  somebody else's input chose it, its limits are added and the author stays;
- equal values of two authors in `distinct`, `min`, `max` or a group key;
- a copy into another row, for `RepresentsPrincipal`. It says whom that row is
  about. Otherwise a person could join another person's name to their own text.

`trim`, `trimStart` and `trimEnd` keep `AuthoredBy`, `AuthoredFor` and the mark
of their text (LABEL-120, CFC §8.7.2). Another operation joins them only if no
other value decides its result and a person reads the same characters in the same
order. The operation decides this, and not whether the text changed.

These no longer exist: `copied_integrity`, `passed_authorship`, `join_write`,
`overwrite_label`, `without_authorship`, `direct_author`, the repair of a direct
copy in `composition/members.rs`, the private `join` functions, and three of the
four functions for nested values.

## Changes

1. **One pair of operations.** Add `Observed`, `computed` and `passed_on` to the
   kernel, and a test that enumerates every `IntegrityAtom`. Move the machine
   (`branch`, `operands`, `fuel_label`) and `Read` (`observation`, `shared`) to
   `Observed`. No label changes. *A person notices* nothing. About +250, −200.
   Depends on nothing.
2. **Values from other instances, and choices in a query.** Starts when
   [#11066](https://github.com/commonfabric/labs/pull/11066) has landed. Replace
   its label code and `without_authorship` by `passed_on`. Convert the rows
   "pass on" of the table outside `state.rs`. `passed_on` is used only if the
   result has the same stored encoding as its source. A record that
   `canonical_distinct` rebuilds is a new record; its fields keep theirs. Remove
   the repair of direct copies, and the code that takes the mark from a value of
   another server (`resolve` and `remote_ingest` in `exec/src/remote/`, which
   change 10 of plan 9 deletes; first find what drops or keeps the mark on the
   path of `cf-peer/1`), so that a typed link opens there too. Tests:
   `exec/tests/execution/authorship.rs` gets a table of operations, each with
   one author, two authors, and a private choice that must keep the text from a
   second person; `workloads/tests/pattern_test.rs` shows a text of another
   instance. From this change on, `attest` adds nothing to a value that carries
   another person's authorship. *A person notices:* an embedded board, and
   "latest note", say who wrote each text. About +450, −250. Depends on 1.
3. **A person's own copy.** `write_field`, `create_row`, `commit`, `stamp_field`
   and `stage_editor` call `cfc::write`. Remove `passed_authorship`,
   `join_write` and `copied_integrity`. `attest` looks for another person's
   authorship in the value and its parts. Without any, it states what it states
   today: `AuthoredBy` in a person's session, `AuthoredFor` in an agent's,
   nothing in a firing. Otherwise it adds nothing, and `admit` refuses if the
   field requires the claim. A live edit keeps the author of a shared text if
   the text was empty or only that person's, and the edit is typed. Plan 3 says
   which arguments and tab fields are typed. The server puts the mark of change
   6 on these too, and `passed_on` carries it. Tests, each with `if`, a loop and
   a helper: Bea pins Ada's text and the row names Ada; Bea cannot store it as
   Bea's, alone or in a record; `text + "!"` and a template are Bea's in such a
   field and have no mark, so a link made of them stays closed; Ada's text that
   Bea's event trims still names Ada, and Bea cannot store it as Bea's; a text that the
   pattern put into the input has no mark; an agent's copy names Ada and not the
   agent; Ada's private text pinned by Ada stays unreadable for Bea. Topics then
   stores the trimmed address of a link and draws it as a link. *A person notices:* a pinned message says who wrote it, and a link that
   somebody typed into a topic opens in a private space. About +350, −420.
   Depends on 1; on change 5 of plan 3, because a click would otherwise store
   Ada's text as Bea's in every field; and on the change of plan 2 that gives
   each write its own label, which itself needs only change 1 of this plan.
4. **One read.** This and change 5 can wait until everything else has landed: no
   refusal and no leak depends on them. Replace the rows "read" of the table by
   `cfc::read`, one file for each commit. `first_rows` uses `cfc::write`; its
   refusal "Protected creation requires a labeled instance" belongs to plan 2.
   Keep `Row::index_label`, which works on class numbers, and test it against
   `read`. Test: one row, read by handler, view, reference, member, window,
   index and rule, gives one label. *A person notices:* a page and a button
   agree on who may see a value. About +350, −550. Depends on 2 and 3.
5. **Close the old way.** Make `join_ids`, `observe` and `declare` private.
   Convert `outbox/dialog.rs`, `client/presence.rs`, `client/local_model.rs` and
   `client/prediction.rs`. Keep `Datum::joined_label` alone. About +120, −250.
   Depends on 4. Changes 1 to 5: about +1,520, −1,670.
6. **The mark is set when the text arrives.** This comes before change 1. The
   server and the browser's prediction put `cf:direct-event` on each typed field
   of an event, by the rule of `person_input` (`verify/src/plan.rs`). In place
   of `exported_verb.is_none()` they ask whether this event was selected by an
   export ID (`Authority::Export`). The machine passes the mark on, drops it
   when it computes, as it does with an author today, and `join_write` keeps it.
   `direct_author`, `copied_input`, `event_field` and `in_unconditional_entry`,
   which find a copy by the shape of the code, go. `direct_author` takes the
   author only from a label whose integrity is a single `AuthoredBy`. Look for
   other places that do so before the event's label gets a second entry.
   Bookmarks checks the trimmed text, stores it as entered, and draws
   `<a href>` in place of `cf-link-preview`, which draws nothing. Tests, in the
   guide's four places: a typed address stored after an `if`, in a loop and
   through a helper opens; `trim`, `+` and a template do not have the mark;
   neither has a call by export ID, a value from a guest frame, or one that an
   agent sends. Until change 5 of plan 3, a text that the pattern put into the
   field counts as typed, as today. *A person notices:* bookmarks open in a
   private space. Depends on `may_follow` alone, which is in the kernel.

## Stored data and running clients

Rows keep the labels that they have. A copy stored without an author, or under
the wrong one, stays so until somebody writes it again; the store cannot tell
which ones those are. Plans do not change.

## Cost

- *Per event and per page:* `join_ids` has a memo and `observe` has none, and
  more values will have integrity. Give `passed_on` a memo in change 1, without
  labels that have a deadline, as in `join_ids`. The key holds everything that
  the result depends on: the class numbers of all sources, the one of `by`, and
  whether that is data or a declaration.

- *Per stored row:* one class number for a field whose label differs from the
  row's. The table of classes grows with pairs of author and readers.
- *Incremental evaluation:* rows and groups store class numbers and are joined
  when they are read. `eval/query/rows.rs` groups by readers alone. Check that
  `ProviderIndexes` and shared views do.
- *Measure* processor time and allocations for one event and one delivery with
  1,000 rows by 1, 10 and 100 authors, before and after changes 1, 2 and 3. Stop
  if a delivery takes more than 3% longer.

## Risks

- *A value gains an author that is not true.* The table test in change 2 fails
  when an operation is added to the plan format without a case.
- *The value's own label counts as a reason for choosing it.* `read_field` adds
  it to the operands first. `passed_on` must get what was observed before that,
  as `select` does.
- *More texts carry the mark.* `direct_author` gives none after a branch, and
  today a plain read sets the branch. In the target a condition adds its limits
  and leaves the mark (LABEL-109). Test a typed address stored in one arm of an
  `if`: the link opens if the condition is public, and not if it is private.
- *An app copies another person's text into a field for one's own words.* It
  names the wrong author today. Run `bin/cf test patterns/` for change 3. Lunch
  Poll, Topics, Lobby and FabriChat declare such fields.
- *A comparison of whole labels starts to fail* because one side now has an
  author, for example in `same_visibility`.

## Specification

- LABEL-116 already states the rule. Add: `min`, `max` and `distinct` choose a
  value; equal values keep only common evidence; it holds for values of other
  instances and for writes by any event. LABEL-108 and LABEL-112: a session's
  copy keeps its author as a firing's does.
- The comment on `AuthoredByCurrentUser` in `base/api/cfc.ts` says that whoever
  stores a copy of another person's text is its author. It holds for text that
  they paste, and not for text that code moves. Correct it with change 3.
- LABEL-109 releases a URL that "carries a person's authorship". It has to say
  "the mark of a text that a person entered", as the code does.
- LABEL-72 and LABEL-73 name `cfc::read` and `cfc::write`.
- CFC: the open text on claims about the acting person
  ([specs#50](https://github.com/commonfabric/specs/pull/50), §8.15.12) needs
  one sentence: "The runtime does not add `AuthoredBy` for the acting principal
  to a value that reached the write unchanged and carries the authorship of
  another principal; §3.1.6.2 keeps its integrity as it is."
