# Declared one-time release

A person writes something only they can read, then presses a button to post it
where others can read it. This plan lets a compiled pattern do that with an
ordinary `push()` or assignment. The author declares which action releases the
value and which field receives it. Each press releases the text that was on
screen, once, to the readers of that field.

Compiled patterns have no way to say this. A reviewed control proves that a
person pressed it and which values it showed, but the confidentiality check
still refuses the write
([reviewed writes](../specs/compiled-row-runtime/conformance-statement.md#reviewed-writes-and-confidentiality)).

A posted comment is a new value with its own readers, so no grant is involved.
Grants are for sharing that someone may later take back.

## What an author writes

An invented example: a judge drafts a tasting note in private and posts it to
everyone in the room. `ReleasedByAction` is a proposed name. It requires the
same handler and gesture as `TrustedActionWrite`, and also declares the release.

```text
interface Note {
  text: ReleasedByAction<string, typeof post, "PostNote", "TastingRoom">;
}

interface RoomState {
  draft: PerUser<OnlyMe<Default<string, "">>>;
  notes: Default<Note[], []>;
}

const post = handler<{ text: string }, RoomState>(({ text }, state) => {
  if (!text.trim()) return;
  state.notes.push({ text });
  state.draft = "";
});

<section data-ui-pattern="TastingRoom" data-ui-event-integrity="TastingRoom">
  <p>{state.draft}</p>
  <button data-ui-action="PostNote" discloses={[state.draft]}
    onClick={() => posting({ text: state.draft })}>Post to everyone</button>
</section>
```

Here `OnlyMe<T>` stands for `Confidential` with the current principal as its
only reader, and `posting` is `post(state)`.

### Restricting who can read it

The readers are whoever the receiving field admits. A field with no
restriction, like `text` above, admits everyone who can read the space, which is
the default for every field. To post to fewer people, the author restricts the
field with the usual `Confidential` type:

```text
type ForJudges<T> = Confidential<T, readonly [UserRole<"judges">]>;

interface Note {
  text: ForJudges<
    ReleasedByAction<string, typeof post, "PostNote", "TastingRoom">
  >;
}

interface RoomState {
  judges: Principal[];
  draft: PerUser<OnlyMe<Default<string, "">>>;
  notes: ForJudges<Default<Note[], []>>;
}
```

`Confidential` takes a list of clauses, and a reader has to satisfy every one.
An `AnyOf` is a single clause, and satisfying any one of its entries is enough.
`ReleasedByAction` takes no audience of its own, so a field has one place that
says who can read it.

### Passing the value

The value to release is passed as an argument of the action. LANG-122 already
limits those arguments to disclosed values, the rows of the lists around the
control, and what the person entered. If the handler reads `state.draft`
itself, that read stays private and the write is refused. The compiler error
should say to pass the value as an argument.

## The rule

The specification defines the rule
([specs#158](https://github.com/commonfabric/specs/pull/158)). This section
describes what it means for a pattern.

A label is a list of clauses, and a reader has to satisfy every one. A clause
can list alternatives, and satisfying any one of them is enough.

When a verified gesture by a person starts the handler, the runtime relabels
each released argument for that run only:

- A clause that names the person as one of its alternatives becomes "that
  clause, or the readers of the declared field".
- Every other clause stays as it was.

All existing write checks then run unchanged.

| Who may read the value | Who presses | Posting to everyone in the space |
| --- | --- | --- |
| Ana | Ana | Allowed |
| Sofia or Tomas (one clause) | Either of them | Allowed |
| Sofia or Tomas (one clause) | Lin | Refused |
| Restricted by Sofia and also by Tomas (two clauses) | Tomas | Refused, because Sofia's clause stays |

A person is named by a `User` alternative, including one that comes from a
roster (`UserRole`). Being able to read the space, or satisfying a policy, does
not count as being named. The label alone decides whose press is enough, so a
pattern that needs several approvals gives each person a clause.

A value restricted to the person's own home space should be releasable too. The
first version does not include it, because the specification has to settle how
that restriction compares with one that names the person.

What follows from the rule:

- **The declared audience is the limit.** A value released to the judges still
  cannot be written to a field everyone reads.
- **Other private values stay private.** If the handler also reads a second
  private value, the write is refused.
- **The handler can check the text first.** The new label applies before the
  handler runs. The check for an empty note above therefore reads the released
  value, and a note that passes it can still be posted. For an empty note the
  handler returns and nothing is posted.
- **The source does not change.** The draft keeps its label, and later edits to
  it need another press.
- **A stale press releases nothing.** The browser cancels a press if the
  control, its row, or a disclosed value, label or provenance changes before the
  press completes, even if the original value returns (CLIENT-65). The server
  refuses the action if a disclosed value or label has changed by the time it
  commits (CLIENT-72), and uses each gesture once (CLIENT-69, LABEL-77). The
  person can then press again.
- **The release cannot be undone.** Deleting the note does not make people
  unread it.

The handler may post a changed form of the text, such as a trimmed one, since
that reveals nothing beyond what the person saw. A pattern that needs the exact
approved words adds an integrity requirement to the field.

### Clearing the draft

A commit also counts the old value of each field it overwrites. Clearing the
draft in the same handler would therefore bring its private label back into the
check when the draft was filled from another private value. For the field a
released argument came from, the commit uses the released label for the old
value too. This applies only if the field still holds the value that was
disclosed.

### Limits of the first version

- A released argument is one stored field, passed unchanged. It holds text, a
  number, a boolean or a principal, which are the values a control can disclose.
  Attachments and computed values come later.
- All fields released by one action have the same readers. Different readers
  are a compile error, because one press could not describe both.
- When the audience is smaller than the space, a list that receives a new row
  needs the same readers. Everyone who can read the list sees that a row was
  added.
- The browser shows the posted value once the server confirms it.

## Which patterns may release

Any pattern may, with one press. The owner decided this on 2026-12-22. The
shell adds no confirmation, and the pattern needs no endorsement.

The release still depends on a real press. The shell signs it, and pattern
code, guest frames and delegated sessions cannot produce it (CLIENT-90). The
audience comes from the field's declaration in the verified plan, so neither
the event nor the handler can choose a different one.

A deployment that sets `require_plan_endorsement` still refuses reviewed
actions from plans it has not approved (CLIENT-70), and that covers releases.
CLIENT-70 calls running without that setting a temporary default. If the
default changes, a pattern will need approval before it can release.
LABEL-97 proposes that an approval can carry over to a later version of a plan.
On such a deployment, a version that adds a release or widens its audience
needs a new approval.

### Open problem: misleading buttons

A signed press proves which control was pressed and which values it was sent. It
does not prove that the button said what it would do, or that the text was
visible. A hostile pattern holding someone's private mail could label a button
"Next" and publish the mail when that person presses it. Each press exposes at
most the values that control disclosed.

The specification proposal records this as an open problem (§14.3.13). A later
change could reduce it without adding a step, for example by having the shell
refuse a press when the disclosed text is hidden or off screen.

## What has to change

This is a semantic gap under the
[CFC correspondence procedure](../development/cfc-spec-correspondence.md), so
the specification comes first.

1. **Specification.** [specs#158](https://github.com/commonfabric/specs/pull/158)
   proposes the release as a form of §8.12.7 route 3, with the prose, the
   pseudocode and the Lean proofs. It needs the owner's ruling.
   [specs#111](https://github.com/commonfabric/specs/pull/111) proposes a
   release for standing derivations, without a gesture. The two should share
   one definition of who holds a clause.
2. **Kernel.** One pure function takes the label, the person and the audience,
   and returns the new label.
3. **Compiler and plan.** Add the type. Record the action, the audience and the
   source field of each released argument, and have the verifier recheck them.
   The static flow check (D18) uses the released label.
4. **Execution and server.** Relabel the arguments after the gesture is
   verified and before the handler starts. Use the same label for the disclosed
   field's old value at commit.
5. **`cf test`.** `.presses()` performs the release as the browser does. An
   ordinary `.sends()` does not.
6. **Documents.** Update LANG-121, LANG-122 and LABEL-94, the conformance
   statement, [the authoring guide](../common/patterns/compiled.md#review-a-saved-copy),
   and the description of
   [reviewed pattern actions](../development/cf.md#reviewed-pattern-actions),
   which says these controls cannot release private data.
   LABEL-94, which releases a pattern reference to one destination, becomes a
   case of this rule.

Code that lands before the ruling stays behind a setting that defaults to
refusing, because it admits writes that are refused without it.

## Tests

| Case | Expected |
| --- | --- |
| Post a private draft and clear it | Another person reads the note, and the draft is empty |
| Post a draft that was filled from another private field, and clear it | The same |
| Call the handler without a press | Refused |
| The draft changes between display and press | Refused, and nothing is posted |
| The handler reads a second private value | Refused |
| Either of two people named in one clause presses | Posted |
| One of two people named in separate clauses presses | Refused |
| Post to a field restricted to the judges, then read as a judge | Readable |
| The same, then read as someone who is not a judge | Not readable |
| Write the released value to a second field with more readers | Refused |
| Press a control in a pattern nobody endorsed | Posted, with no confirmation |
| The same, on a deployment that requires endorsement | Refused |
| A guest frame or a delegated session sends the event | Refused |
| Press twice quickly | One note, because the first press clears the draft |

## Not covered

- Sharing that can be taken back. That uses grants (§4.3.5).
- Text that any of several people may read but all must approve. That needs a
  consent policy (§5.3.4).
- Releases with no person present, such as a summary that stays up to date.
