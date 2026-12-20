# Mixed List

The
[mixed-list workload](../../../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#workloads)
describes independently installed message plans in a common list. The consumer
names one interface. The sample providers export it from a stored title, a
computed title and another instance's bound output.

## Constructs used

| Kind                    | Source use                                                                                                                                                                                                                             |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rows and references     | A collection of member references with viewer-independent title, order and fallback text. A nested note declares its own policy and is read only in the selected detail.                                                               |
| Types and policy        | Defaulted space membership, distinct title integrity, and user-confidential fields. A provider exports a writable seen flag and a bound verb. Calls resolve under the caller's authority.                                              |
| Context and handlers    | State-bound verbs for selection, paging and occurrence-local expansion. Reference equality checks current membership before a member call or write. The runtime supplies caller, space and session policy.                             |
| Derived reads and views | Sort and suffix window over interface fields, equality lookup for a direct selection, per-row JSX, and a reader-local value read only for the selected member. Provider JSX owns its own display and exposes compatible output fields. |

## Member integrity

| Provider               | Title integrity                                                                                                                                            |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `StoredTitleMessage`   | The stored title declares the survey's `https://commonfabric.org/cfc/survey/mixed-list/StoredTitle` atom with `Integrity`.                                 |
| `ComputedTitleMessage` | Seed the subject and prefix without either title atom. The computed title carries neither.                                                                 |
| `BoundTitleMessage`    | `RequiresIntegrity` requires the bound title to carry `PolicyCertified` for `mixed-list-title-review`. The harness supplies the attestation at the source. |

The common list interface accepts all three readable titles. Inspect the titles
individually to observe the stored atom, the computed title with neither atom,
and the bound title with its source certification. The nested note retains its
own confidentiality label. A bound source that lacks the required certification,
including one carrying only the stored-title atom, makes that provider's title
unavailable under LANG-91 and LABEL-92. A strict read that needs that title
propagates the refusal.

## Decided without the specification

- Read the list strictly, using a fallback text field as the minimum and showing
  details on demand. At equal order keys use occurrence order. Start with the
  latest 30. Each occurrence owns its expansion flag. The seen flag belongs to
  the viewer at the provider, even when that member occurs in more than one
  list.
- Allow any admitted reader to select an available member. Marking seen goes
  through the provider's user-scoped binding or its verb, with admission at
  commit. The interface supplies no authority from the caller's possession of a
  member reference.

## Specification problems found

- DATA-69 and LABEL-40 let an owning schema permit skip on an occurrence row and
  require the reader to opt in. No export expresses either declaration, or a
  partial aggregate label. A withheld member of a schema that declines skip must
  still refuse a skip read. The fixture uses the strict default. It does not
  filter on a field claiming that its owner permits skip.
- DATA-70 separates reading occurrence membership from dereferencing a member.
  VIEW-85 retains one interface row per member, with unavailable marks on fields
  and those marks after all values in the index. VIEW-82 has a strict or
  permitted-skip decision when a required field is refused and propagates
  pending or syncing. The line between a display-only dereference allowed to
  show a placeholder and an operator's required field matters for title and
  fallback text. LANG-92's guards have no authoring exports. The view reads the
  minimum directly and leaves unavailability to propagation, without supplying
  dummy text or encoding a reason as a domain field.
- VIEW-86 keeps viewer-dependent state out of the interface relation. Seeing or
  changing a flag on one member demands only that member's current value. The
  source leaves the title's physical origin to the provider. Binding updates
  across spaces should appear only on arrival. DATA-47 describes a sparse field
  override, but the authoring package has no override authoring form. A
  previously overridden member should still supply the same interface to this
  reader.
- LANG-84 describes mounting a member's view and LANG-86 through LANG-90
  describe creating or applying a late-bound pattern kind. The package exports
  neither an instance mount nor a PatternRef with input binding. The fixture
  shows the minimum and reads provider-specific details through named interface
  fields. Installing new kinds, admission of unauthorized plans, and population
  at benchmark scale belong to the runtime and workload harness.
- DATA-27 and DATA-31 identify occurrences separately from their rows. The
  language exposes member identity alone for a direct selection or event.
  Rendering can keep state per occurrence, while identifying one of several
  occurrences of the same instance in an event needs an occurrence reference.
  LANG-70 also needs to reconcile its list of dynamic call targets with
  LANG-85's calls through an interface verb.
