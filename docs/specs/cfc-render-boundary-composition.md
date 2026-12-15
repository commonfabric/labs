# Render boundaries

[Client and rendering](compiled-row-runtime/09-client-and-rendering.md)
defines the template and its sink classes. Each hole names a typed column
and a destination. The client writer in
`runtime/row-client/src/render/sinks.ts` checks the element and destination,
including URL attributes and the property list for each component.
[Labels and policy](compiled-row-runtime/08-labels-and-policy.md) defines
the checks on the rows available to the client.

## Cell harness

The harness still loads the HTML reconciler. The rules below govern that
implementation and the [CFC conformance statement](cfc-conformance-statement.md).

## Invariant: boundaries compose monotonically

A render boundary is a trust gate around a subtree. Nesting one boundary inside
another may only ever **tighten** the effective policy — never relax it. Two
consequences a reviewer can check directly:

- An **inner** boundary cannot widen, shed, or re-permit anything an
  **enclosing** boundary restricted.
- An enclosing boundary's "this subtree is clean" signal (rendered content for
  confidentiality; `textIntegrityState="ok"` for text integrity) must hold for
  **every node it transitively encloses**, not just its direct children.

Violating either is a security bug: the first launders trust (untrusted content
renders under a boundary that was supposed to vouch for it); the second is a
false "verified" over content that failed the enclosing boundary's bar.

## Shelf audience (`cf-shelf`, `shelfMark`)

A Shelf is a region whose viewer is told that what it shows is theirs alone.
`<cf-shelf>` makes its children one, and the `shelfMark` prop makes a single
element one, its own props and bindings included
(`#childRenderPolicyForNode`, `#ownRenderPolicyForNode`). Inside a Shelf the
render policy carries an audience, `RenderPolicy.privateAudience`, beside the
ceiling. The ceiling asks whether this viewer may see a value. The audience
asks whether the stored value shown is one that anyone else may read, which
the ceiling cannot: it admits a value with no label, a clause of alternatives
one of which names the viewer, and a space the viewer reads.

The statement is about the stored value that is shown, not about what it was
made from. A value a computation makes from a private input and a shared one
is stored under the private input's clause, and renders inside a Shelf: the
shared input is still readable by its readers, and the value made from it is
not.

The specification gives a display one audience, the acting user, and a ceiling
to fit (§8.10.6). It has no region that declares an audience of its own. The
fit below, and the choice of which reads it fits, run ahead of a ruling under
the `SPEC-PENDING` marker in `audienceRefusal()`
(`runtime/html/src/worker/display-fit.ts`), which
[`cfc-conformance-statement.md`](cfc-conformance-statement.md) §13 records.

**The audience.** It is the `User(<principal>)` atoms of the host's configured
root ceiling (`viewerAudienceOf()`). The ceiling's `PersonalSpace` entry and
its bare DID are left out. A root ceiling that names no person, as a host with
the display ceiling turned off has, gives the empty audience, under which only markup
shows. Boundary props are read statically, so a Shelf takes no audience
from its props, and a Shelf inside a Shelf has the same audience.

**The fit.** `audienceRefusal()` runs first in `readRefusal()`, before the
exchange rules and the ceiling fit, on each read that a value reaches the page
through:

- It fits the reads one at a time, as `collectConsumedLabel()` reports them
  in `payloadReads()`: every read of a document's payload, of a labeled
  document or not, with the confidentiality in force at the path it was made
  at, an entry replacing the one above it within its component, and the
  confidentiality in force over each part below that it took in: the
  contents at its path, which an entry labeling only a container's shape or
  membership does not speak for, and each labeled path below. A read
  fits when each of those labels holds a clause whose every alternative is in
  the audience (`confidentialityWithinAudience()`), so a field released from a
  private record does not fit under the record's own clause. The labels a read consumed are a join,
  which carries the clauses of the most restricted part read and is silent
  about a part with no label: a read of a row holding an unlabeled title and
  a reference to a private note consumes the note's clause and nothing else.
- It fits the clauses as stored. The exchange rules resolve a clause naming a
  space to one naming the viewer for every reader of the space, so a value
  released to a space fits the viewer's ceiling for each of them.
- A read covered by no clause does not fit, and neither does a value behind
  which no payload was read or whose labels could not be read.
- Four kinds of read are not among those fitted. A link-resolution probe, and
  a read of a slot the same read followed a reference out of, observe a
  reference and none of the content, which is fitted where the reference
  leads: one private field of a row everyone shares fits, and the row does
  not. A scheduler's dependency read and a read of a content-addressed
  document hold no value a pattern wrote.
- The ceiling fit runs afterwards, unchanged. A value has to pass both.

**Markup.** A compiled pattern's view is stored in documents its setup writes,
which carry no label, and each child and each prop of a view node is delivered
through a cell. Four things are fitted as markup: a view node a child cell
delivers; text held among the children of the view node the child was found
in, and the value of one of that view node's own props (`#isInlineViewPart`);
and a child that delivers nothing. A read of markup that no stored entry
labels, at, above or below its path, is admitted. A read of markup that an
entry does label, as the output of a computation over labeled data is while
`cfcFlowLabels` is `persist`, is fitted like any other read. A list, a record,
a value delivered through a reference, and a binding are never markup.

**CFC debt: the markup rule.** The intended policy is that a Shelf shows a
value only if no one but its viewer can read it, and shows the pattern's own
source, which is not a value anyone wrote at run time. Principled CFC would
tell the two apart by a claim the runtime mints on a view document, naming the
compiled pattern that wrote it, and would admit markup only under that claim.
No such claim exists, so the rule is enforced in the render worker by shape:
it admits view-shaped content in a document with no label, which is wider than
a pattern's own source:

- A pattern that copies an unlabeled value into a view node it returns, as a
  computation building JSX from a value it read does, renders that copy
  inside a Shelf.
- Anyone who can write an unlabeled document can write a view node into it. A
  shared row whose field holds a view node in place of a string renders inside
  a Shelf that shows that field, and so does an edit to the view document
  itself.

Nothing stored tells such content from the markup a pattern's setup wrote.
Paying the debt down needs one of two things CFC lacks: an integrity claim on
view documents that says what wrote them, or a label that unlabeled data of a
space takes from where it lives.

**Composition.** A Shelf only adds a refusal:

- A render boundary inside a Shelf keeps the audience, whatever it
  declassifies. Declassification is a release against the ceiling and does not
  change who can read a stored value.
- A nested render inside a Shelf is decided on everything the bound cell
  reaches (`#rootPolicyCovers` is false there), since the render mounted from
  it starts from the root policy and carries no audience. A sub-piece's view is
  stored without a label, so a nested render of one shows nothing inside a
  Shelf.
- A reference sink a trusted component hands to a worker operation
  (`REFERENCE_BINDING_SINKS`) is decided like any other binding inside a
  Shelf.
- The mark reaches the page only on an element whose props are held to the
  audience: `#queueOps` drops a `shelf-mark` prop or binding for any other
  element. An element that gains or loses the mark is replaced, not updated
  in place, so that the props set on it are decided again
  (`#shelfMarkChanged`).

**What a refusal shows.** A refused child is replaced by the blocked
placeholder with the text "Not shown: this part isn't private." A refused prop
or binding is withheld. Each Shelf above the refused value is told through its
`blockedInside` prop, set when the first value inside it is refused and
cleared when the last one no longer is (`#noteShelfRefusal`); a view's own
`blockedInside` prop is dropped. A value refused by the ceiling alone, or
whose space is out of reach, is not counted. The denial is reported as
`render-shelf-audience`.

Regression guards: `test/worker-reconciler-cfc-shelf.test.ts`, and
`test/shelf-compiled-view.test.ts` for the view a compiled pattern stores.
