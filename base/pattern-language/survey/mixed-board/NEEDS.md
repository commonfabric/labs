# Mixed Board

The
[mixed-board workload](../../../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#workloads)
lists, orders, filters and searches a collection of independent plans through
the board minimum. The source includes providers with a stored summary and a
computed checklist summary.

## Constructs used

| Kind                    | Source use                                                                                                                                                                                                                                                                                                   |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Rows and references     | Collection of member instances and an editor roster. Card minimum has title, status, order and summary, plus a writable status and a rename verb. A drop refers to a source and optionally an anchor, with a typed column and position.                                                                      |
| Types and policy        | Space-scoped members, scoped display and drag state, typed optional selections, structured confidentiality on private controls and a tagged destination. The provider's bindings retain their own write policies.                                                                                            |
| Context and handlers    | Viewer for edit controls and event issuer for writes. Check board editor and current membership, verify that an anchor is still in the destination, and move by reference. Set the destination through the provider's field in the same event. Delegate rename to the member after checking board authority. |
| Derived reads and views | Text search on title and summary, status filters, per-column counts, stable provider order and bounded windows, direct selection, JSX drag-source/drop-zone events and equivalent button controls. A sub-pattern owns each card occurrence's expansion state at one application site.                        |

## Decided without the specification

- Use Open, Doing and Done. Default to manual occurrence order, with ascending
  provider order and text relevance available as read views. Offer visual drag
  and keyboard moves in the unfiltered manual view. A typed command's
  destination always refers to manual order. Start at 30 cards per column and
  count all matching contributors to the column.
- Allow the board owner and listed principals to change shared board order. A
  provider still decides whether that principal can rename it or write through
  its status binding. A refused provider write must abort the entire move under
  LANG-40 and LABEL-45. Use a named source reference and recheck the anchor
  rather than relying on display position or data supplied by the event as a
  proof of access.

## Specification problems found

- VIEW-77 through VIEW-78 and VIEW-85 through VIEW-86 describe a maintained row
  per member even when fields are unavailable. They also require
  viewer-independent fields in the relation and cross-space values to appear
  when the change arrives. The source derives its windows, counts and search
  results only from required interface fields. The authoring package lacks
  guards for pending, syncing, refused, erroneous or obsolete fields. A card
  whose summary is syncing should retain its occurrence. A query requiring that
  field is unavailable, and an order over a marked field needs the specified
  mark ordering. A refusal cannot become a blank summary or a count of zero.
- The owning plan's skip permission and the reader's skip request have no
  authoring types. DATA-69, VIEW-82 and LABEL-40 keep refusal, permitted skip
  and syncing distinct even in a mixed collection. Counts use strict semantics
  with no private substitute. LABEL-91 needs a type for a possibly partial
  column count when a later read explicitly asks for permitted skip.
- PatternRef and partial binding are absent. Creating a member whose plan the
  board does not name, refusing an uninstalled kind, and mounting the selected
  member's own plan remain open. The fixture can open and rename a member that
  implements the interface. LANG-85 also permits the member call that LANG-70
  omits from its closed-call-graph exceptions.
- A drop needs a typed compiled row or occurrence reference. The authoring JSX
  inherits a permissive cell payload from the existing drag components. This
  fixture names the desired typed row in the binding. L.3 and the renderer need
  to agree on that payload and on targeting a specific occurrence of a
  duplicated member. Converting an address or a position supplied by the drag
  event to a reference would not preserve DATA-60 and DATA-61.
- LABEL-45 decides whether a reference write is admitted. The notes on sent
  event principal and fenced cross-space commit are still open. The move
  requires all-or-nothing behavior across order and provider status, including
  when a remote grant is revoked. The source does not split it into separately
  committed host actions.
