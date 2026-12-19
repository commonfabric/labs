# Render boundaries

[Client and rendering](compiled-row-runtime/09-client-and-rendering.md)
defines the template and its sink classes. Each hole names a typed column
and a destination. The client writer in
`runtime/client/src/render/sinks.ts` checks the element and destination,
including URL attributes and the property list for each component.
[Labels and policy](compiled-row-runtime/08-labels-and-policy.md) defines
the checks on the rows available to the client.

## Cell harness

The [archived enforcement matrix](../history/specs/cfc-enforcement-matrix.md)
records the Cell harness settings. For current coverage see the
[engine profile](compiled-row-runtime/conformance-statement.md).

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

A surface showing a projection must respect its viewer's read authority.
Apply the invariant above to every nested view. The
[client contract](compiled-row-runtime/09-client-and-rendering.md) defines
the permitted sinks and the checks at delivery.

The [archived audience rule](../history/specs/cfc-conformance-statement.md#13-a-display-region-that-declares-an-audience-8106-pending)
records the scope of the `SPEC-PENDING` marker in `audienceRefusal()`
for the Cell harness.
