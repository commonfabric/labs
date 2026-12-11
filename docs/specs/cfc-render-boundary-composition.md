# CFC render-boundary composition

How nested CFC render boundaries (`<cf-cfc-render-boundary>`,
`<cf-cfc-authorship>`, `<cf-shelf>`) combine in the HTML worker reconciler
(`runtime/html/src/worker/reconciler.ts`, `childRenderPolicyForNode`).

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

## Confidentiality (`maxConfidentiality`)

Composes by **intersection / narrowing**. `narrowMaxConfidentiality` intersects
the parent bound with the boundary's local bound, so an inner boundary can only
lower the ceiling. `declassifyConfidentiality` accumulates as a union but is
gated by the render declassification policy (fail-closed under `deny`).
Regression guard: "preserves an outer unlabeled-only boundary through an
unbounded child boundary" in `test/worker-reconciler-cfc-render-policy.test.ts`.

The ceiling in force at a node gates what reaches the page from that node by
the same fit (`canRenderLabelUnderPolicy`). The fit is a set of functions in
`runtime/html/src/worker/display-fit.ts` and `display-fit-atoms.ts`, taking the policy and the sources a
decision consults (the exchange-rule resolver, and the membership and
module-policy providers a decision watches), so that every display sink in
the worker decides by the same code. Each read that a value reaches the
page through is decided on the labels of the cell the read starts from and on
the labels the read consumed, and the ceiling has to admit each. The cell's
labels are those at its own node, which include a label its handle carries and
what its ancestors' labels cover, and, when its path resolves through links to
another place, the labels at the node there, which gather every link the
resolution followed (spec §8.2.7). A field labeled below the node decides the
read only where the read reaches it and so consumes its label, since a
dereference is decided on the observations actually made (spec §8.2.4). A
label that cannot be read is refused. The consumed labels are those of
every document the read passed through, including one behind a link crossed
part way along the path and one a link inside the value leads to, and those of
each slot holding a link the read followed, which a dereference retains
(spec §4.6.3).

The ceiling at the root is the one the host declares when it initializes the
worker (`renderConfidentialityCeiling`), and the worker renders and answers a
host's reads under it. A host that declares none is given the default display
ceiling for the principal the runtime acts as (`defaultDisplayCeiling()`),
which admits that principal's own identity atoms and the prompt-caveat family,
with author declassification denied, since a display boundary that no authored
policy covers is fitted against that ceiling (spec §8.10.6). A host that wants
no ceiling declares `null`, and then nothing it reads is gated and nothing it
renders is, beyond the authored boundaries around it, whose declassification
it denies or allows as it declares. The shell's per-profile opt-out
(`cfcRenderCeiling`, `docs/development/EXPERIMENTAL_OPTIONS.md`) is that
declaration, with declassification allowed. A
`WorkerReconciler` built outside the worker, such as the in-process renderer
and the test VDOM materializer, takes the ceiling it is given and none when it
is given none.

- A cell child, and a cell mounted as the root, renders as the blocked
  placeholder while the ceiling refuses its read. A text child
  `table.key("row").key("name")`, where `row` links to a document of its own,
  is decided on that document's label as well as the table's. A view a child
  reaches through a link, as a pattern's output does through `[UI]`, is part
  of the child's read, so a refused view renders as the placeholder.
- A property whose value is read through a link, or is an object the view's
  schema does not state, is read by a sink of its own and decided on that
  read. A property the ceiling refuses is not set, and is removed if it was.
  That covers a cell passed as a property (`<span title={cell}>`) and, in a
  view read from a cell, as a pattern's view is, a property that links to one
  and an object or `style` property holding such a link. A literal property,
  a `style` object holding no link among them, is decided with the props
  object it sits in: it is set directly while the ceiling admits that object's
  own label, and read by a sink of its own, like the others, while it does
  not, as when the view or its props are linked from a document of their own.
  An object written inline in a view built outside a cell sends a cell it
  holds as a link, not as the cell's value.
- A `$` binding is made only while the ceiling admits the worker's read of
  the bound cell, under the cell's schema. A binding whose component read
  contract entry (`runtime/runner/src/component-read-contract.ts`) is
  `complete`, its `schema` reading everything the component shows from it, is
  decided on that read instead, so a field the component does not read does
  not withhold it and a field it reads decides it however the handle is
  typed. `cf-profile-badge` `profile` is one: the badge shows a profile's name
  and picture, which a viewer may see even when the profile's private share
  inbox pointer is refused. `cf-code-editor`'s mention lists are not, since
  the editor reads each mention's destination, a cell its read hands it, for
  the name it shows. The entry decides whether the component is handed the
  handle; each read the component makes through it is decided again by the
  host read gate, as the next item says, so a read beyond the entry is
  refused where the root ceiling refuses it. Inside a boundary that lowers
  the ceiling, or under an authorship boundary, a complete binding is
  decided on everything the bound cell reaches instead, as a nested render
  root there is, since the host read gate does not hold the component's
  reads to that boundary. A browser test mounts each complete entry's
  component over a handle that records what it reads, and fails on a read
  outside the entry that it does not list with its reason, as it lists the
  badge's read of its space's root for the seal. A nested render root is
  decided on the reads its component makes as well, as the nested-render
  paragraphs below describe. The worker keeps reading the bound cell and
  removes the binding when a write leaves that read consuming a label the ceiling
  refuses, or while the read cannot complete, as when a space it reads is out
  of reach: a read that cannot complete is never taken for an empty one. While
  a `cf-render` or `cf-picker` binding is withheld because the space of the
  read refusing it is out of reach, the element holds the access placeholder
  (`data-space-access-lost`) as its child, the one a cell child of an out of
  reach space renders as, and the component shows its children while it holds
  no value for the binding. The placeholder carries nothing read from the
  space, and goes once the read completes and decides the binding again. A
  binding withheld for any other reason leaves the element empty.
- The binding hands the host a live handle. Each read the host makes through it,
  and through any cell it opens by address, is answered by the worker's host
  read gate (`runtime/runtime-client/src/backends/host-read-gate.ts`), which
  decides it as a render at the root is decided: on the labels the read
  consumed, under the root ceiling, with the same exchange-rule resolver and
  membership and module-policy providers. That covers a get, a pull, an
  initialization that finds a stored value, a subscription, decided again as a
  render is, a record's field list, and a metadata read. A refused read reaches
  the host as a refusal, never as an empty value. The refusal names the kind of
  label that refused it, and nothing of the label: one stored at the cell's node
  or above it (`stored`), one the read consumed below the node or behind a link
  (`consumed`), the one the cell's schema declares where nothing stored applies
  (`schema`), or labels that could not be read (`unreadable`). A read reaching a
  document whose stored envelope this build cannot interpret is refused as
  `unreadable`, and so is a read under a schema that cannot be walked for its
  labels, as one nesting a schema that carries its own definitions cannot yet
  be. The host knows the read it made, and could learn the first three by making
  narrower reads; the kind tells it whether a label refused the read or a
  failure to read one did. A read answered once first loads the access lists and
  policy manifests its decision consults and does not already admit, since
  nothing would decide it again when one arrived; it waits on the spaces holding
  them, and one that fails to load leaves the decision to what the replica
  holds. The gate holds a read to the root ceiling, not to a boundary around the
  element, which is why a complete or nested-render binding inside a boundary
  that lowers the ceiling is decided on everything its cell reaches. Two host
  reads are still answered without the gate, and each is an open gap, since each
  consumes labels (spec §8.2.4): resolving a cell's links to the address they
  land on, which is how the profile badge reads its space's root for the seal,
  and a cell's label view, including one carried on a ref or a link inside a
  value, which names the paths of its labeled fields.

Each decision is made again when what its read consumed changes, labels
included, and when the membership those labels name changes, and only a
change in the decision is emitted. A trusted host component that never shows a
value from a binding, handing the reference to a worker operation and showing
only what that operation answers, declares the binding in
`REFERENCE_BINDING_SINKS` beside the reconciler, and the reconciler hands it
the handle whatever the bound cell holds. A read the component makes through
that handle is still decided by the host read gate, which refuses a member
the cells such operations work on, such as a room's policy cell, so the
component reads nothing through the binding: the operation follows the cells
in the worker, with the worker's authority, and tells the component when what
it answers changes. `cf-custody-seal` is one, whose dialog shows what the
seal's preparation answers, and `cf-custody-answer` another, which shows the
answer the seal published, sent by the worker's custody answer watch as the
host read gate decides a read of it. What each operation sends a host is
listed with why in `host-read-dispositions.ts`. The declaration is reviewed
like the component itself, since a component that shows what such a binding
holds releases it past the ceiling.
Regression guards: `test/worker-reconciler-cfc-prop-ceiling.test.ts`.

`cf-render` shows what its `cell` binding names only through renders of its
own, each mounted from the cell's reference under the root ceiling, the way the
shell mounts a piece opened by its address. A render that displays the piece
opens it the way navigating to it does (`getPiece` with `runIt`); running it
adds values to render and changes no gate. What reaches the page through it
passes the same confidentiality gates as opening the piece, the blocked
placeholder included, with the exceptions listed below. Such a binding is a
nested render root. The component read contract
(`runtime/runner/src/component-read-contract.ts`) gives each bound property a
`schema`, the read the component makes of it, and for a nested render root
`renders`, the paths from the bound value to the references the component
mounts a render from. A path is a list of steps, each a property name or `"*"`
for every element of an array, and the empty path names the binding itself:

| Component and property | `renders` |
| --- | --- |
| `cf-render` `cell` | `[[]]` |
| `cf-cell-link` `cell` | `[[]]` |
| `cf-picker` `items` | `[["*"]]` |
| `cf-map` `value` | `[["markers", "*", "popup"], ["circles", "*", "popup"]]` |

The reconciler decides such a binding on the read the component makes of it,
`schema` as `componentReadSchema()` resolves it against the schema the bound
handle carries, and on a read of each reference at a path in `renders`, which
is read as `cf-render` reads its cell, with `NestedRenderReferenceSchema`
(`{ asCell: ["cell"] }`). That read follows the reference's links to the
document it lands on, consuming the label of every document they pass through
and of the one they land on, and reads none of that document's contents, which
are left to the nested render; a schema stored on a link along the way does not
change it. `cf-render` reads its own cell that way. `cf-picker` reads its list
with `pieceListSchema`, each item a reference. `cf-map` reads its value under
the schema its binding stores, so a value whose schema reads each popup as a
reference is decided popup by popup, and a value read under `any` is decided on
everything its popups reach. `cf-cell-link` reads its cell as `cf-render`
does: it follows the reference to the cell it lands on, shows that cell's
`[NAME]` through a host read of its own, and mounts a drag preview's render
from it. A FabriChat room's row is the case this decides: the link to the room
stores the room's schema, which reads every profile on its roster, and decided
on that schema, the binding would be withheld from a viewer for any room whose
roster holds a profile someone else owns.

Each reference is read at the slot holding it in the document the links on the
way resolve to, so a schema stored on one of those links, which can declare the
reference a reference, does not end the read at the reference's own link. One
refused reference withholds the whole binding, which hands the component one
handle to the whole value; the reconciler has no binding that hands over part
of one. A value that cannot be read, a link on the way that does not resolve,
and a position on the way that the component's read holds as a reference each
withhold the binding as any read that cannot complete does, rather than
counting as a value with no references. A label the value's schema declares for
its references is fitted on the read of the value, and so decides wherever that
read consumes no stored label, even for a reference whose own document carries
one.

A component qualifies for `renders` when its own reads of the binding go no
further than its `schema` and the documents its references land on, and
everything it shows from beyond them comes through a render mounted from a
reference, or through a host read of a cell a reference lands on, which the
worker's host read gate decides under the same display fit as a render
(`runtime/runtime-client/src/backends/host-read-gate.ts`). The entry is
reviewed like the component itself. The replication walk reads a property by
its `schema` and does not read the empty path, which is the nested render's to
read.

The exceptions hold for every reference a nested render root decides:

- The binding is withheld while the ceiling refuses the reference: when the
  viewer may not see the entry holding it, when a document along its chain of
  links is refused, and when the piece's own node is refused, because
  resolving the reference reads the labels there. A field of the piece
  labeled below its node is decided by the nested render, when that render
  reads it. A label the slot's schema declares decides
  only where the read consumed no stored label. A `cf-render` or `cf-picker`
  whose binding is withheld shows nothing, and a `cf-map` whose binding is
  withheld shows no value, where opening a refused piece shows the
  placeholder. A `cf-render` or `cf-picker` whose binding is withheld because
  a space its read reaches is out of reach shows the access placeholder
  instead, as the `$` binding item above says.
- A nested render applies the root ceiling, and none of the declassification
  or text-integrity requirement of a boundary around the component. A
  boundary that only declassifies admits more than the root, so there the
  binding keeps the component's read, and what the boundary would release
  shows as the placeholder, as when the piece is opened by its address.
  Inside a boundary that lowers the ceiling, or under an authorship boundary
  that verifies text integrity, the nested render would not be held to what
  the element is, so there the binding is decided on a read of everything the
  bound cell reaches, whatever the slot declares, and a piece holding anything
  the element's ceiling refuses shows nothing. That read fits confidentiality
  only: under an authorship boundary, a piece whose text carries no
  endorsement still binds, and its nested render shows that text.
- `cf-render`'s `cell`, `cf-picker`'s `items` and `cf-map`'s `value` are also
  remote loads (`REMOTE_LOAD_PROPS`), so the reads that decide the binding are
  fitted on the fetch ceiling as well, and the nested render keeps what a
  caveated view inside the piece would load from loading, as opening the piece
  does.
- The component's own reads through the bound handle, such as the piece menu's
  Data panel, are each decided by the host read gate, as for every binding.

Regression guards: `test/worker-reconciler-cfc-nested-render.test.ts` and
`test/worker-reconciler-cfc-cell-link.test.ts`.

## Text integrity (`requiredTextIntegrity` / `allowLiteralText`)

Composes the same way — the meet of the parent and inner policies (CT-1796):

- `requiredIntegrity` = **union** of every enclosing boundary's required atoms
  (more enclosing requirements ⇒ stricter).
- `allowLiteralText` = parent `&&` inner (an absent parent is unconstrained); an
  inner boundary can never re-enable literal text an enclosing boundary forbade.
- A boundary that requires no atoms, as an authorship boundary whose author
  names no principal does, admits no cell text, and that holds for the text
  inside it whatever an enclosing boundary requires. Regression guard: "hides
  text inside or around an author that represents no one" in
  `test/worker-reconciler-cfc-text-integrity.test.ts`.
- A block is attributed to **every** enclosing boundary — the policy carries the
  full set of enclosing boundary node ids (`boundaryNodeIds`), and
  `markTextIntegrityBlocked` stamps all of them — so no enclosing boundary can
  stay `"ok"` over content that failed its bar.

Until CT-1796 the text-integrity path **replaced** the enclosing policy at each
inner boundary and attributed blocks only to the nearest boundary, breaking both
halves of the invariant (an inner `allowLiteralText` could re-admit attacker
literals; an outer boundary stayed `"ok"` over a blocked descendant). The
block-attribution machinery (`refreshTextIntegrityBoundaryState`,
`hasTextIntegrityBlockForBoundary`, `markTextIntegrityBlocked`) landed in #4366;
the replace-not-compose policy dated to #3321 (text integrity enforced by
default). Regression guards: the four "nested text integrity …" steps in
`test/worker-reconciler-cfc-render-policy.test.ts` (two mount-time, two reactive
block/unblock).

Text is checked against the label stored on the document that holds it, at the
text's path, counting only the entries a read of the text consumes, so an entry
recording where a link came from counts for nothing. A text child and a declared
text property (`TEXT_INTEGRITY_PROP_SINKS`) are checked the same way. The
documents a read passes through on the way do not count. Integrity on a document
that holds a link endorses the link, not the current contents of the document it
links to (spec §3.7.2, §8.2.4). So a text child `table.key("row").key("name")`,
where `row` links to a document of its own, is shown only when that document
carries the required atoms. The integrity `table` carries is not counted, and
neither is an endorsement scoped to the link, since both describe the link
rather than the text. A requirement derived from an `author` cell is read the
same way: the `represents-principal` atoms counted are those on the document
that holds the author's value.
Regression guards: `test/worker-reconciler-cfc-text-integrity.test.ts`.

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

## What the renderer tells `cf-shared-from`

`cf-shared-from` shows whose standing share its `$source` is. The reconciler
decides that (`#observeShare`) and tells the element through two props a view
cannot set, `shareState` and `profileVerified`; `#queueOps` drops a view's own
writes and removals of either on such an element.

The source has to be a standing share sheet as `standingSheetOwnerOf()` in
`runtime/runner/src/cfc/standing-share.ts` accepts one, which is the rule
[`cfc-persisted-declassification.md`](cfc-persisted-declassification.md) §3.1
states for a reader: the writer's lock, one author in the label, and that
author's address, all three. The sheet also has to be stored in the space of the piece the view was
mounted from, since the mark calls that space's readers everyone here; the
space of a fragment the view transcludes does not count.
The verdict is given only while the node's render policy admits the source and
the root ceiling names exactly one person, and it
is decided again when the element's props, the source or the profile change.
It adds no refusal and releases nothing: what renders inside the element is
decided as it is anywhere else.

## Nested pattern outputs

A pattern embedded in another pattern's view reaches the reconciler as one
cell: the parent's `$UI` holds a link to the sub-pattern's result document, and
`renderCellChild` fits that cell's label against the ceiling before rendering
anything below it. A label covering the result document decides the whole
sub-view — the sub-pattern's headings, its controls, and the render boundaries
inside it, which the walk stops short of.

The labels a sub-pattern's result document carries are the ones its own fields
earned. A field aliasing an argument cell carries that cell's label through the
link machinery. A field fed by a lift or a sub-pattern carries the join
that module makes onto its own result (`applyArgumentIfcToResult`, called from
`runtime/runner/src/builder/module.ts`), and every module's output cells carry
the join of its input cells' labels (`connectInputAndOutputs`, defined in
`runtime/runner/src/builder/node-utils.ts` and called from `module.ts` and
`pattern.ts`), which covers a built-in whose result is written at run time
rather than declared. And under
`cfcFlowLabels: "persist"` the per-transaction join is written as a `derived`
component on each value write target; at `observe` it only reaches a
diagnostic, and at `off` nothing derives it.

No module is excused that input join. A module labeling its outputs below the
join of its inputs makes §8.9.1's flow-precision claim, which that section
holds to trust in the executing implementation for `flow-taint-precision` under
the acting user, and a graph is assembled before there is one. What the join
states is not §8.9.2's measurement: the build transaction reads nothing, so
§8.9.2 applied there yields the empty label, which is the argument the next
paragraph makes for a pattern's own root. It is a static over-approximation of
what any future attempt could consume, and it is the floor rather than a first
guess — it mints a `declared` entry, and a path's effective label is the join of
all its components, so the `derived` component above adds to it and never
narrows it. A label narrower than the join is therefore available only through
§8.9.1's trust gate, and nothing in the runtime evaluates that concept.

The two build-time mechanisms differ in what each ranges over.
`applyArgumentIfcToResult` runs once per module factory, joining the schema
that module declares for its argument onto the result schema it declares — or
onto `true`, for a module that declares none; every node minted from that
factory is given what it returns. `applyInputIfcToOutput` runs once per node,
over that node's own edges. Neither takes a join over a pattern's argument as a
whole, so a field a lift or a sub-pattern produces carries what its own edge
carries: a confidential argument field's label reaches the fields that read it,
and a public field beside it stays public.
`runtime/runner/test/cfc-argument-ifc-propagation.test.ts` measures both
halves of that over one result.

A handler's write targets take no build-time label, and that is the division
rather than a gap in it. A handler node is built with `outputs: {}` and the
cells it is handed sit in `inputs.$ctx`, so the per-node join has nothing to
write onto, and the event stream the factory returns is one of those inputs
rather than an output. What a handler writes is decided when it runs, and CFC
§8.12.8 puts the label for it — §8.9.2's conservative join over the attempt's
journal, plus §8.9.3's output labels — in the `derived` component, under
replace-on-overwrite. The `cfcFlowLabels` dial is what persists that component,
and §18.6.3's conformance matrix marks `enforce-explicit` with propagation
`off` a conforming state, because that ladder rung consumes declared policy
alone. Reaching for a build-time stand-in here would put a measurement in the
component §8.12.8 reserves for declarations, which is the join
`factoryFromPattern` stopped taking.

A built-in that writes its own schema over its output's link composes that
label back in rather than replacing it. Four do: `mapWithPattern`,
`filterWithPattern` and `flatMapWithPattern` stamp a result-container schema
onto the cell their node factory has just labeled, and a named aggregate stamps
a scalar one. `schemaCarryingLinkIfc` in `runtime/runner/src/cell.ts` carries
the label onto what they write. CFC §8.5.4.3 requires it: a decomposed
collection operation's coordinator taints its own structural writes —
container, membership, order, length — with what its journal consumed. §8.9.2's
propagation takes the output container's confidentiality from the source
container's, through `lengthPreserved` for a map and
`propagateCollectionConstraint` for the two that change length. The label lands
at the container root, which is the conservative shape rather than the
pointwise one: `joinSchema` flattens a source's member-level atoms in with its
container-level ones, so what §8.5.6.1 keeps apart as member and structural
confidentiality arrives together.
`runtime/runner/test/list-result-schema.test.ts` measures a labeled source and
an unlabeled one. An aggregate reduces without per-value attribution, so
§8.17.1 gives its scalar the join of its contributors — a count and a sum are
that section's own examples — and
`runtime/runner/test/cfc-argument-ifc-propagation.test.ts` measures one.

The declared result schema adds none of its own: `factoryFromPattern` stores
the schema the author declared, so a pattern that accepts a confidential
argument does not thereby label its own view. That division is §8.12.8's. It
gives the `declared` component schema `ifc` declarations and explicit
store-label operations under a monotone discipline, and gives a transaction's
measured dependency to the `derived` component under replace-on-overwrite,
because a ratchet applied to a measurement is the label creep that section
opens by ruling out. A join taken over the shape of an argument schema
measures no transaction, so the declared component is not where it belongs;
the flow join above is. §8.9.1 reaches the same place from the other side, for
the collection helpers it is written about: where a runtime can decompose an
operation, the conservative join is a structural fact of the journal and no
claim is involved. A pattern body reads no value, so the join over its build
transaction is empty by construction.

Two consequences follow. The
render boundaries a sub-pattern declares are reached, so a nested
`declassifyConfidentiality` reaches the parent policy as a union
(`childRenderPolicyForNode`), fail-closed to nothing under a
`"deny"` declassification policy. And the write-policy grant recorded for each
result binding (`recordOutputSchemaPolicyInputs`) is the schema at that
binding's own path rather than one raised by a root entry, which narrows the
grant — the direction that refuses rather than admits.

`runtime/runner/test/cfc-argument-ifc-propagation.test.ts` holds each builder
against its own schema, and `runtime/runner/test/pattern.test.ts` measures
where the label reaches the result instead.
`runtime/runner/test/cfc-builtin-output-ifc.test.ts` holds each LLM built-in
to the input join, at both dial settings. The `cfc-render-policy-demo`
integration test drives the composed case under the ceiling.
