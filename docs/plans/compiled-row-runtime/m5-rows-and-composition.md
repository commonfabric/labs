# M5 Rows that own state, and composition

Milestone 5 of [the implementation plan](README.md). It builds what lets one
pattern use another: instances and bindings, a sub-pattern per row, state
owned by a row, collections of instances, values that come from elsewhere,
and writes through references.

Workloads: "A room" and "A Home" in
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads).
The room is a FabriChat room opened and sent to, at 30 and 120 messages,
where message rows own state and embed sub-patterns, and one message is of
a pattern the room's plan does not name. The Home is created for the first
time and opened cold, with values from other spaces.

Specification:
[Data model](../../specs/compiled-row-runtime/05-data-model.md), from
"Instances and bindings" to "Where a value comes from", and
[Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md#writes-through-a-reference).

Needs: [M4](m4-views-and-demand.md). The work packages on writes need the
ruling on D6 before they are merged.

## Why this is its own milestone

A runtime that cannot give a row its own state pushes that state into the
parent's relations under keys the author builds, and a runtime that follows
every field as a possible link pays for a graph walk on every read. This
milestone has to give authors both capabilities at the cost of a join.
Whether it does is a measured question: a room with 10,000 messages reads
the same number of rows to open as a room with 120.

## Order

1. M5.1 writes the tests.
2. M5.2 to M5.5 run at the same time.
3. M5.6 waits for the ruling. If the ruling is not in, the milestone's gate
   is taken without it and M5.6 stays open, and no later milestone assumes
   it.
4. M5.7 and M5.8 take the figures.

## Work packages

### M5.1 Tests for composition

- [ ] **Goal.** T-DATA-4 to T-DATA-21 exist. Those a package below names
      fail against M4's engine. The others (T-DATA-4, T-DATA-5, T-DATA-13,
      T-DATA-16, and T-DATA-19 to T-DATA-21) are written here too, and each
      either fails or is recorded as already passing.
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/composition/`.
- **Tests to write.**
  - A sub-pattern applied to each row of a stored collection keeps its
    state per row across a reorder, a filter that hides and shows the row,
    and a restart.
  - A sub-pattern applied to a filtered, mapped, or sorted collection has
    the identity of the input row. One applied to a join has the pair's.
    One applied to a grouping has the grouping value's.
  - An instance that has never been written reads as its defaults and has
    no stored row.
  - A collection that holds instances of two plans is read with one query
    per plan and not one per element.
  - A field supplied by another instance's output, by a reference, and by
    an override each read the same as a stored field, and the reader's plan
    is the same in all three cases.
  - A bound input whose shape does not match is refused when it is bound.
  - A refused source reads as a refusal. A missing binding and a source
    space that does not exist read as unavailable (XSPACE-1). An empty
    source reads as empty. The reader tells the three apart (T-DATA-11).
  - A recursive shape with a cycle terminates and returns each row once.
  - A reference obtained while a principal had access returns a refusal
    after the access is revoked, in a handler, in a view, and through a
    binding (T-DATA-4).
  - A value read through a reference taken from a confidential list
    carries the list's label, with a public target (T-DATA-5).
  - Two tabs of one user and a second user: a draft stays in its session,
    a preference follows its user across a reopen, and a shared change
    reaches both users (T-DATA-13).
  - An imported value, a connector's response, and an event argument that
    each have the shape of a reference are stored as data, and none can be
    dereferenced (T-DATA-16).
  - A create event replayed with every argument a client can supply
    yields a new row or a refusal and changes no existing row. Two issuers
    who state the same thing hold two rows (T-DATA-19).
  - After an option is removed, votes that referred to it read the
    reference as absent, and a new option with the same name has a new
    identifier that no vote refers to (T-DATA-20).
  - A handler that copies a per-user preference into a space-scope field
    is refused where the user's label does not flow to the field's
    (T-DATA-21).
- **Done when.** Each test a package below names fails for the reason it
  states, and the record lists which of the others already pass.

- **Local evidence.** The
  [composition acceptance](../../../runtime/core/tests/composition/child_occurrences.py)
  covers default-only child reads, scoped writes, reorder, filtering, restart,
  removal, and statically linked child code. See M5.3 for the tested boundaries.

### M5.2 Instances and bindings

- [ ] **Goal.** Installing an instance records its plan, its owner, and one
      binding row per input: a value, a reference, or a query with
      parameters. A reader's query plan is joined with its bindings when the
      instance is planned.
- **Read first.** Data model: DATA-30 to DATA-37.
- **Files owned.** `runtime/core/exec/src/instances/` and the `instances`
  and `bindings` tables.
- **Rules.** A bound query is evaluated at its source with the reader's
  parameters. Nothing is fetched whole and filtered at the reader. A field
  is matched by its permanent identifier and never by position.
- **Tests.** T-DATA-10, T-DATA-18. A bound query over 10,000 rows with two
  matches sends two rows, counted at the source.

- **Local evidence.** The operator resolves an independently compiled installed
  child by plan and component digest. It validates the bound projection and
  permanent relation and field IDs. Reordering the declarations does not affect
  this check. The resolved child code is kept with its consumer. Durable value,
  reference, and parameterized query binding rows remain open.

### M5.3 State owned by a row

- [ ] **Goal.** A sub-pattern applied per row is one plan. Its state is one
      relation with an owner column. A row is written on first write. A
      handler takes its owning row implicitly.
- **Read first.** Data model: "State owned by a row".
- **Files owned.** The owner-column handling in `runtime/core/store/` and
  `runtime/core/exec/`.
- **Rules.** The owner of a derived element is traced to the stored rows it
  came from. A plan whose owner cannot be traced is refused by the
  verifier.
- **Tests.** T-DATA-7, T-DATA-8, T-DATA-15. Rows read to show 50 messages
  with state are the same at 120 and 10,000 messages.

- **Local evidence.** The
  [child occurrence acceptance](../../../runtime/core/tests/composition/child_occurrences.py)
  compiles an authored card, installs a consumer of its pinned fragment, and
  exercises both patterns in Chromium. A sorted, filtered issuer-owned
  projection keeps the same child across reordering, hiding, showing, and
  restarting. Default-only reads allocate no state row. A child write creates
  sparse state, removal retires it, and reused cross-owner or hidden-row
  handles are refused. The installer checks permanent field IDs independent of
  their order before linking child code.
- **Local shared-row evidence.** The
  [shared occurrence acceptance](../../../runtime/core/tests/composition/shared_occurrences.py)
  installs authored public issuer rows with viewer-owned sparse child state.
  The child correlates a declared public projection field at the current bound
  owner key. The verifier restricts its write to the actor-and-owner state key
  and refuses unrelated reads and access to that state from other verbs.
  Chromium, HTTP and SSE check defaults, two actors, replay after restart, and
  owner deletion. A view's position counts public and that actor's private
  changes, so another viewer's write generates no visible change or position
  increment. Deletion visits child states by their indexed owner field.
- **Local nested evidence.** The
  [nested occurrence acceptance](../../../runtime/core/tests/composition/nested_occurrences.py)
  imports a two-verb card and applies it under a kept public parent projection.
  The compiler checks the immediate parent key and the installer checks direct
  public projections, request-minted parent identities, and request-minted
  placement changes. Reorder and reopen preserve existing tokens. Reparenting
  gives the same leaf a fresh placement token and preserves its sparse per-user
  state. Returning to a former parent still requires the new token. A removed
  parent hides its tasks from the nested screen and stops their child
  actions. A leaf retains its state when it is detached or reparented.
  Removing the leaf retires its state. Chromium covers two viewers and both
  scoped card verbs.
- **Scalar child inputs.** A nested card can bind named scalar
  presentation arguments from its authorized current row, parent row, root
  view or a literal. The imported task card receives its board's title.
  Renaming the parent changes the argument while preserving the child token
  and its saved state. A separately installed consumer can bind a different
  value to the same pinned card fragment. The linker checks the parameter
  types and keeps each application's binding.
  [Nested card fixture](../../../runtime/core/tests/composition/nested_occurrences.py)
- **Open.** Independent value, query, and reference bindings, joins and groups
  as owners, dynamic instance collections, and D6-governed reference writes
  still need executable evidence. The local public input requires neither
  delegated authority nor transfer across spaces. Shared-resource timing was
  outside this evidence.

The [Room Assignments pattern](../../../row-patterns/samples/room-assignments.tsx)
has an authored public inner join over stored string keys. Integer keys are
also accepted. Each projected row has a key encoded from the ordered pair of
input row keys. Duplicate values remain separate pairs. The declaration
sets a result limit and projects named scalar fields from either side.
The evaluator groups the right relation once and walks the left relation in
row-key order. The native and Wasm profiles run the same evaluator. The
[installed and wire comparison](../../../runtime/core/tests/composition/keyed_join.py)
measures a fixed result at three input sizes. This join reads its input
snapshots when evaluated. Index-backed storage execution, maintained results,
outer joins, protected inputs and child state on join pairs remain open.

The [Room Utilization pattern](../../../row-patterns/samples/room-utilization.tsx)
uses ordinary TypeScript to count, sum, minimize and maximize matching Integer
columns for each room in a bounded public window. An empty room reports
zero bookings and seats, with null extrema. The key remains the room's
stored row key when reservations arrive. The evaluator creates one
accumulator per distinct key in the bounded left window and scans the
right input once. The source uses `filter` once per parent in the written
expression, then reads its length and reduces its Integer values. A sum
starts at zero. An extremum starts at null and takes the first matching
value before applying the standard `Math.min` or `Math.max`. The compiler
emits the same plan as the explicit `summarizeRows` spelling.
[Installed and wire comparison](../../../runtime/core/tests/composition/grouped_summary.py)
exercises empty groups and twenty summaries at three input sizes.
[Room Bookings](../../../row-patterns/samples/room-bookings.ts) also uses
ordinary TypeScript `map` and `filter(...).length`. A strict equality
between declared parent and child keys, an explicit parent row key, and
a literal sorted window let the compiler emit the same grouped evaluator.
The [correlated-count fixture](../../../runtime/core/tests/composition/correlated_count.py)
runs the authored source on the installed host and compares native and
Wasm. Index-backed execution and maintained grouped results remain open.

### M5.4 Collections of instances

- [ ] **Goal.** A collection whose elements are instances of different
      plans is stored as references and read by grouping the references by
      plan and running one query per plan.
- **Read first.** Data model: "Collections of instances".
- **Files owned.** The grouped-read operator in `runtime/core/exec/`.
- **Tests.** T-DATA-6, T-DATA-12. Queries run for a list of 50 elements of
  three plans number three and not fifty.

### M5.5 Where a value comes from

- [ ] **Goal.** The four indirections are known per column before a read:
      view columns from the plan, bindings from the instance, reference
      columns from the owner's types, and overrides from a sparse relation
      with a mark per column.
- **Read first.** Data model: "Where a value comes from".
- **Files owned.** `runtime/core/exec/src/sources/` and the `overrides`
  table.
- **Rules.** A reader declares nothing. A column with no override costs
  nothing more than a stored column. The first override of a column
  replans its readers and rebuilds its maintained views once.
- **Tests.** T-DATA-9, T-DATA-11, T-DATA-14. A relation with no overrides
  reads the same number of rows as before this package. The first override
  of a column is followed by one rebuild, counted.

### M5.6 Writes through a reference

- [ ] **Goal.** A plan declares the fields it writes through each reference
      it takes. Each write is admitted at commit by integrity, under the
      requirements stated on the field, on the reference, and on the
      recipient's input.
- **Needs.** The ruling on D6 in
  [Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).
- **Read first.** Labels and policy: LABEL-45 to LABEL-50.
- **Files owned.** The write-admission check in `runtime/core/kernel/`,
  under the correspondence gate, and the declaration check in
  `runtime/core/verify/`.
- **Tests.** T-LABEL-14, T-DATA-17.

### M5.7 The room's plan and figures

- [ ] **Goal.** A FabriChat room as a plan written by hand, with message
      rows as a sub-pattern, and the room targets reported beside floors and
      controls.
- **Read first.** The FabriChat source from
  [the language lane](language-lane.md)'s L.1.
- **Files owned.** `runtime/core/workloads/fabrichat/`.
- **Rules.** The room's targets are measured at 30 and 120 messages, and
  its counts also at 10,000. A cold open is reported with its counts, and a
  difference in time between sizes at equal counts is explained before the
  gate. The message of a pattern the room's plan does not name is shown
  through its own plan, or through the declared fallback when that plan is
  not installed.
- **Role.** One implementer and the measurer.

### M5.8 The Home's plan, and the first screen

- [ ] **Goal.** Home as a plan written by hand: first-time creation, which
      instantiates its default pieces, and a cold open that reads values
      from other spaces on the same server. The options for the first screen
      in
      [Client and rendering](../../specs/compiled-row-runtime/09-client-and-rendering.md)
      are each measured on the room and on the Home, and the owner chooses
      one.
- **Read first.** The Home source from the language lane's L.1. Client and
  rendering: "The first screen".
  [Across spaces and servers](../../specs/compiled-row-runtime/12-across-spaces-and-servers.md):
  "Reads across spaces".
- **Files owned.** `runtime/core/workloads/home/`, and the first-screen
  path in `runtime/row-client/`.
- **Rules.** Creation is one event and one batch. A cold open is one
  response. Reads of other spaces on this server use the path M6 will
  generalize, and anything built here for it is the smallest thing that
  serves the Home.
- **Role.** One implementer, the measurer, and the owner for the choice.

## Gate

- M5.1 passes in both builds, and the recomputation test of M4.1 passes for
  every view in the room's plan.
- The room and Home targets hold.
- Rows read to open a room and to send are the same at 120 and 10,000
  messages.
- The first-screen option is chosen and recorded.
- A relation with no overrides and no bindings costs what it cost in M4.
- M5.6 is merged, or it is recorded as waiting for its ruling.
