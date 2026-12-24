# A private shelf in the compiled row runtime

A handover for review of the whole design. Nothing here is merged, and no pin
moves to it before that review.

## Why

A pattern wants a place on screen where a person can trust that what they see
is shown to nobody else, so that private and shared state never look alike.
The Cell runtime had one, `cf-shelf`, and the rule behind it is archived as
[item 13 of the old conformance statement](../history/specs/cfc-conformance-statement.md#13-a-display-region-that-declares-an-audience-8106-pending).
The compiled row runtime had no shelf: a pattern could write "only you" around
any value. Review of the people components asked for the shelf back as a
trusted component, told what it may show by the runtime and not by the
pattern.

Two rules were asked for. The first is built on this branch. The second is
not, and the reason is below.

## The policy in plain terms

- **What is secret.** A value a pattern stores for one person with the label
  `Confidential<T, [User<CurrentPrincipal>]>`: a kept note, a draft, a choice.
- **Who may learn what.** The person the label names learns the value. Nobody
  else learns the value, that it exists, how many there are, or which branch
  of the view it selected.
- **What the shelf promises.** Everything a shelf draws from a value is
  readable by its viewer and by nobody else. Where the pattern puts some
  other value in a shelf, the viewer is told that a part is not shown, in
  the shelf's own words.
- **What is released.** Nothing, by the first rule. The shelf is a display
  region and shows a value only to the person who could already read it.

## Rule 1: the display floor (built, proposed as CLIENT-132)

The text is CLIENT-132 in
[module 09](../specs/compiled-row-runtime/09-client-and-rendering.md#what-a-client-is-sent).
It is the declared-audience display region of
[specs#124](https://github.com/commonfabric/specs/pull/124), option B, with
the audience fixed to the acting user.

| Part | Where | What it does |
| --- | --- | --- |
| The fit | `LabelDictionary::fits_audience_id`, `runtime/core/kernel/src/dictionary.rs` | True when the label, read as stored, has a clause every alternative of which is a `User` fact of the clearance. False for a label with an exchange unit or a module policy. Carries the one `SPEC-PENDING` marker, for specs#124. |
| The check at display | `Target::display`, `fits_shelf`, `runtime/core/exec/src/render/targets.rs` | After the ordinary sink check passes, a hole inside a shelf is fitted. A text hole that does not fit becomes the shelf's words under a public label. A hole that selects a branch is withheld. |
| Branches and lists | `Builder::visit`, `runtime/core/exec/src/render/mod.rs` | A branch whose selector was withheld draws no arm, the default included. A list row whose record does not fit is not drawn. Arms and items inherit the shelf. |
| Confinement | `shelf_children`, `runtime/core/verify/src/plan/sections.rs` | Inside a shelf a plan has text, text holes, branches, lists and markup with constant attributes. A hole in an attribute or property, a nested view, a guest frame and a reviewed action are refused at verification. |
| The element | `runtime/ui/src/v2/row-components.ts`, `runtime/client/src/render/sinks.ts` | `cf-shelf` with its existing look and `density`. The words for a refused value arrive as the hole's text, so the element holds no check of its own. |
| The test harness | `runtime/core/workloads/src/pattern_test/controls.rs` | `cf test` draws a view with a renderer of its own, from delivered rows. It calls the same fit, so a pattern's test sees what a browser shows. |

No plan format, wire message or sink class changed. A hole's place inside a
shelf is read from the template, as its other destinations are. The server
and the browser's own executor build a scene through the same function, so
both hold the floor.

**Classification** under
[`cfc-spec-correspondence.md`](../development/cfc-spec-correspondence.md): a
semantic gap, built ahead of the ruling under one marker. It is fail-closed.
The ordinary sink check runs first and unchanged, and the floor can only
withhold what that check admitted. A display with no shelf decides as before.

### What the floor does not establish

- **A value computed from a private input and a shared one fits.** The
  runtime's label for a computed value is the join of its inputs, and the
  join of `[User(v)]` and no clause is `[User(v)]`. specs#124 asks for the
  fit at each observed location and forbids the join to stand in for them.
  The plan does not record which stored fields one column of a view reads:
  the compiler labels every column of a pattern's root view with the join of
  all of the view's parameters, and a mapped list's columns as `Dynamic`.
  The smallest design that clears this is for the compiler to emit, for each
  column drawn in a shelf, a `LabelExpr::Join` of the `Field` terms that
  column reads, for the verifier to prove it as it proves other derivations
  (CORE-99), and for the shelf check to require each term's declared floor
  to be the viewer's clause. That is a compiler analysis and was left out.
- **One hole drawn inside and outside a shelf is held to the floor in both
  places.** A hole has one value in a response. This refuses more, never
  less.
- **A list row is fitted on its record's label.** A row whose record does
  not fit is left out without a placeholder, so a viewer is not told how
  many rows were left out.
- **The row still carries the value.** The floor decides what a shelf
  draws, not what the viewer may read: every value it withholds passed the
  ordinary checks for this viewer. The hole's binding holds the shelf's
  words, and the row the client is sent holds the value, as it does with no
  shelf. A stricter reading would blank the field in the row, as the
  render boundary's refusal does, at the cost of every other use of that
  field on the page.
- **A value that fails the ordinary sink check is absent, as it is outside a
  shelf.** Only a value that passed that check and failed the floor is
  replaced by the shelf's words.
- **Inputs do not sit inside a shelf.** A property hole is refused there, so
  a text field bound to a private draft is drawn beside the shelf. Holding a
  property to the floor needs a decision on what a refused property shows.

## Rule 2: release by the person's own gesture (not built)

The request was a narrow widening of LABEL-94: a value whose only restrictive
clause is `User(acting principal)` may be written to one named shared
destination when the write is driven by the author's own gesture on a control
the shelf itself draws, bound to the value's digest and the destination.

This was stopped before any code, for three reasons.

1. **The architect has the ruling open, and it is a different rule.**
   [specs#158](https://github.com/commonfabric/specs/pull/158) (opened
   2026-12-22) adds a reviewed release to §8.12.7 route 3. Any reviewed
   control that displayed the value may release it; the audience is the
   declared confidentiality of the receiving field and cannot be supplied by
   the event or the handler; each clause with a `User(actor)` alternative
   becomes "that clause, or the audience" and every other clause stays; the
   intent is consumed in the same commit. It asks for no endorsed surface by
   default, so a control drawn by a trusted shelf is not needed. Its
   conformance note says nothing is implemented in labs and that a labs
   design follows the ruling. A second, narrower rule built here would be a
   competing reading of the same question.
2. **It admits more, so it cannot go in under a marker as rule 1 did.** The
   correspondence procedure lets code land ahead of a ruling only when it is
   fail-closed or behind a setting that defaults to current behaviour.
3. **It is not a contained change.** The handler must receive a widened copy
   of the disclosed value while the stored value keeps its label, the
   release must be bound to the render snapshot's digest of that value
   (CLIENT-65 already signs `discloses_digest`), and the consumed intent must
   be recorded in the commit (LABEL-77). LABEL-94's built release covers a
   pattern reference and one destination and does not carry a value.

**The smallest design that clears it**, once specs#158 is ruled: the release
is declared on the receiving field (the `releasedByReview` annotation of its
§8.8), the control is an ordinary reviewed action (`data-ui-*`, CLIENT-65,
CLIENT-90) whose `discloses` names the hole that shows the value, and the
kernel's commit check widens the copy for a write to that field when the
event carries verified gesture evidence whose disclosure digest matches. The
shelf then needs one change: `shelf_children` admits a reviewed action whose
disclosed holes are all inside the same shelf. Undo is an ordinary handler
that deletes the shared row. It cannot recall what others have read.

The tests the request listed for the release (pattern code, a guest frame, an
`acts-for` session, a synthetic click, replayed evidence, evidence for
another value or destination) belong to that design. CLIENT-90 and CLIENT-66
already refuse the first five for any reviewed action.

## What the demonstration shows

A demonstration pattern, `cf-private-notes` (kept outside this repository), keeps notes under the viewer's clause and
draws them in a shelf. It also puts a shared value in the shelf, to show the
refusal. Sharing a note is typed again into a shared field, the way the lunch
poll submits a private draft: the event's own value is what is stored, and
no label is released.

## Semantics that look missing

- The per-location fit above: the plan has no per-column record of which
  stored fields a displayed value read.
- A row's existence label inside a list is whatever label the row's record
  carries. Whether that is the label specs#124 means by "the label covering
  the whole of what was read there" for membership is not stated.
- A shelf for an audience wider than one person (a pair, a role) needs the
  audience declared in the plan and proved against the ceiling. specs#124
  allows it; CLIENT-132 does not.
- What a control inside a shelf may disclose. With specs#158 a "Share"
  button inside a shelf is the natural place for the release, and the shelf
  then both promises privacy and offers the way out of it. Whether the
  shelf should draw that control itself, so that a pattern cannot dress it
  as something else, is the "misleading control" risk specs#158 records as
  an open problem.
