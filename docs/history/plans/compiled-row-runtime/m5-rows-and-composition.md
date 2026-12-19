---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M5 Rows that own state, and composition

Milestone 5 of [the implementation plan](README.md). It builds what lets one
pattern use another: instances and bindings, a sub-pattern per row, state
owned by a row, collections of instances, values that come from elsewhere,
and writes through references.

Workloads: "A room", "A Home", "A mixed list", and "A mixed board" in
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads).
The room is a FabriChat room opened and sent to, at 30 and 120 messages,
where message rows own state and embed sub-patterns, and one message is of
a pattern the room's plan does not name. The Home is created for the first
time and opened cold, with values from other spaces. The mixed list and
the mixed board are collections whose members are of plans their reader
does not name, up to one plan per member, held to
[the mixed-kind targets](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#mixed-kind-targets).

Specification:
[Data model](../../../specs/compiled-row-runtime/05-data-model.md), from
"Instances and bindings" to "Where a value comes from", and
[Labels and policy](../../../specs/compiled-row-runtime/08-labels-and-policy.md#writes-through-a-reference).

Needs: [M4](m4-views-and-demand.md). The owner has ruled on D6, so the
work packages on writes wait for nothing.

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
3. M5.6 runs with them. Its ruling is in.
4. M5.9 needs M5.4 and M5.5. M5.11 needs M5.2 to M5.4 and M5.6. M5.12
   needs M5.6, M5.11, and [M4.12](m4-views-and-demand.md).
5. M5.13 needs M5.2 and runs beside the others.
6. M5.7, M5.8, and M5.10 take the figures.
7. M5.14 runs last, when M5.9 to M5.13 are merged.

## Work packages

### M5.1 Tests for composition

- [ ] **Goal.** T-DATA-4 to T-DATA-23 exist. Those a package below names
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

### M5.4 Collections of instances

- [ ] **Goal.** A collection whose elements are instances of different
      plans is stored as references and read by grouping the references by
      plan and running one query per plan.
- **Read first.** Data model: "Collections of instances".
- **Files owned.** The grouped-read operator in `runtime/core/exec/`.
- **Tests.** T-DATA-6, T-DATA-12. Queries run for a list of 50 elements of
  three plans number three and not fifty. A member whose plan's shape
  does not match the interface is refused when it is added (DATA-69), and
  a member the viewer may not read is shown as unavailable while the
  others are read (DATA-70).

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
- **Needs.** Nothing more. The ruling on D6 is in
  [Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).
- **Read first.** Labels and policy: LABEL-45 to LABEL-50.
- **Files owned.** The write-admission check in `runtime/core/kernel/`,
  under the correspondence gate, and the declaration check in
  `runtime/core/verify/`.
- **Tests.** T-LABEL-14, T-DATA-17.

### M5.9 Collections of any kind at size

- [ ] **Goal.** A listing of a collection of instances costs what it costs
      with one plan, whatever the number of plans: the interface relation
      with one row per member, written in the batch's transaction by
      running the changed member's plan alone, with its indexes; windows,
      filters, orders, and searches over interface fields that read that
      relation and no member; a view's input set that takes in a member
      plan's relations when the plan joins; and a member's plan loaded
      only for an event, a commit, or a mount.
- **Needs.** M5.4 and M5.5, and M4's derived relations and text and
  vector indexes.
- **Read first.** Queries, views, and rules: VIEW-76 to VIEW-78. Data
  model: DATA-44, DATA-69 to DATA-71.
- **Files owned.** `runtime/core/exec/src/members/` for the interface
  relation and its maintenance, the `Members` operator's planning in
  `runtime/core/exec/`, and the load of a member's plan on demand in
  `runtime/core/server/src/plans/`.
- **Rules.** The compiler is not needed: the interface relation is
  declared in hand-written plans here, and M7 emits it. A listing that
  reads only interface fields loads and evaluates no member plan
  (VIEW-78), and a test counts plans loaded to show it. A listing that
  reads a field outside the interface uses M5.4's grouped read and loads
  the plans of the members it reads (DATA-44).
  The interface relation is rebuilt from its members and compared after
  every event of a generated sequence, as VIEW-22 says for any derived
  relation.
- **Tests.** T-DATA-12's cases at size: with 10,000 members of 10,000
  plans, a window ordered by an interface field loads and evaluates no
  member plan, on a maintained view and after a wake from disk; a change
  to one member's title runs one member plan; a write to a member's
  relation changes the reader's view. M4.1's harness runs for every view
  over the interface relation (T-VIEW-1).

### M5.10 The mixed list, the mixed board, and their figures

- [ ] **Goal.** The two workloads as plans written by hand, with member
      plans generated for 1, 10, and 100 plans and for one plan per
      member, at 1,000 and 10,000 members, and the server rows of the
      mixed-kind targets reported beside the same collection with one
      plan.
- **Needs.** M5.9.
- **Files owned.** `runtime/core/workloads/mixed/`.
- **Rules.** Each figure is printed with its plan evaluations, plans
  loaded, and rows read. The three end-to-end rows of the mixed-kind
  targets need the client and are taken in [M8](m8-client.md).
- **Role.** One implementer and the measurer.

### M5.11 Pattern references

- [ ] **Goal.** A pattern reference is an interned row that names a
      pattern and its bound inputs. Binding, storing with the plan
      installed, making an instance at a site that names no plan, and a
      sub-pattern per row taken from a row's reference all work, with the
      checks made by the core.
- **Needs.** M5.2 to M5.4, and M5.6 for writes through bound references.
- **Read first.** Data model: DATA-72 to DATA-78. Compiler and plan:
  PLAN-88. Pattern language: LANG-86 to LANG-90.
- **Files owned.** `runtime/core/exec/src/pattern_refs/`, the
  `pattern_refs` table, and the `PerRowRef` operator in
  `runtime/core/exec/`.
- **Rules.** A pattern reference grants nothing. An input is bound once.
  The plans are written by hand here, and M7 lowers the source forms.
- **Tests.** T-DATA-22. M4.1's harness runs for every view that applies a
  row's reference (T-VIEW-1).

### M5.12 An integrity a reader requires, and release by a gesture

- [ ] **Goal.** A value that lacks an integrity its reader requires is
      withheld from that reader, by the kernel's own comparison: row modes
      apply, a handler is not run, and a derived value is unavailable. A
      gesture that installs a pattern reference releases the label of
      where it was found.
- **Needs.** M5.6, [M4.12](m4-views-and-demand.md), and M5.11. Its two
  rows of "Rulings needed" have no ruling: an integrity a reader requires,
  and a pattern chosen by a labeled value. Both are built as proposed and
  marked.
- **Read first.** Labels and policy: LABEL-92 to LABEL-94. Pattern
  language: LANG-91.
- **Files owned.** `runtime/core/exec/src/label_test/`.
- **Tests.** T-LABEL-29 and T-LABEL-30.

### M5.13 Shared text and anchors

- [ ] **Goal.** A text field with a version, edits that the core maps
      through the edits committed since their version, anchors and ranges
      that move in the edit's transaction, and anchors made from a
      selection at an old version.
- **Needs.** M5.2, and M2 for the tables.
- **Read first.** Data model: "Shared text". Store and commit: STORE-79,
  STORE-80. Labels and policy: LABEL-95, built as proposed and marked.
- **Files owned.** `runtime/core/exec/src/text/`, and the `text_ops` and
  `anchors` tables in `runtime/core/store/`.
- **Rules.** The mapping is written from the specification and compared
  with CodeMirror's change sets on generated edits. It is the same code in
  both builds, because the client maps with it too.
- **Tests.** T-DATA-23 and T-STORE-25. The server row of the shared-text
  targets, with rows and bytes written per edit at each size.

### M5.14 The chat extensions on the server

- [ ] **Goal.** The chat, its ten message kinds and Sticker, the two
      reaction kinds and Quote, Note, Planner, and Installer as plans
      written by hand, and the server run of
      [the chat extensions workload](../../../specs/compiled-row-runtime/16-chat-extensions-workload.md)
      passing.
- **Needs.** M5.9 to M5.13.
- **Read first.** The whole of that module.
- **Files owned.** `runtime/core/workloads/chat-extensions/`.
- **Rules.** Each plan is in a file of its own, and the chat's file names
  none of the others. A scenario is driven by events sent for each person,
  never by a write to stored state. Each condition is checked by an
  assertion on an identity, a count, or a stored value, and the run prints
  the record the module's "Recording a run" lists. The suite runs with
  both settings off and with both on. A condition that fails is filed
  against the requirement the module's table cites for it, and is not
  made to pass by changing the workload.
- **Tests.** T-VERIFY-5, for the server run.
- **Role.** One implementer.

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
      [Client and rendering](../../../specs/compiled-row-runtime/09-client-and-rendering.md)
      are each measured on the room and on the Home, and the owner chooses
      one.
- **Read first.** The Home source from the language lane's L.1. Client and
  rendering: "The first screen".
  [Across spaces and servers](../../../specs/compiled-row-runtime/12-across-spaces-and-servers.md):
  "Reads across spaces".
- **Files owned.** `runtime/core/workloads/home/`, and the first-screen
  path in `runtime/client/`.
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
- The server rows of the mixed-kind targets hold at each number of plans,
  and a listing of 10,000 members of 10,000 plans loads no member plan.
- M5.6 is merged.
- M5.13 is merged with T-DATA-23 and T-STORE-25 passing, and an edit of
  the shared note is durable within its target.
- M5.14 is merged, and the server run of the chat extensions passes with
  both settings off and with both on (T-VERIFY-5).
- M5.11 is merged with T-DATA-22 passing, and M5.12 with T-LABEL-29 and
  T-LABEL-30 passing.
