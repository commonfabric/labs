---
status: historical
created: 2026-12-14
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# The large-store lane

Part of [the implementation plan](README.md). It makes one space hold a
mirrored store of a million rows and ten gigabytes of text, with every
figure of
[the large-store targets](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#large-store-targets)
held at each size from 1,000 rows to that one.

Specification: the large-store targets and the "A mirrored store" workload
in [Targets and
measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md),
indexes, loading, and large values in [Store and
commit](../../../specs/compiled-row-runtime/06-store-and-commit.md), windows
and derived relations in [Queries, views, and
rules](../../../specs/compiled-row-runtime/07-queries-views-and-rules.md), the
recognized shapes in [Compiler and
plan](../../../specs/compiled-row-runtime/03-compiler-and-plan.md#lowering-derived-values),
[Search](../../../specs/compiled-row-runtime/15-search.md), and bounds in
[Invocation and
outcomes](../../../specs/compiled-row-runtime/20-invocation-and-outcomes.md).

## Why this is a lane

Every other workload stops at 10,000 rows, and a search at 100,000. An
engine can hold all of their targets while it loads each relation into
memory for every request, and the same engine holds none of the targets
here. The work is therefore not a workload added to a finished engine. It
goes through the store, the evaluator, the compiler, and the server host,
and each package below removes one way in which a request's work or the
server's memory grows with what the space stores.

The lane starts when [M7](m7-compiler.md) compiles the workload's pattern
and the contracts lane's row client can drive a server
([C.1](contracts-lane.md), [C.7](contracts-lane.md)).

## Work packages

LS.1 comes first, because every other package is shown by its figures. LS.2
comes second, because a store that goes offline at a bound cannot be
measured past it. The others follow in the order below, which is cheapest
and most enabling first, and packages that own different files run at the
same time.

| Package | Needs | Owns |
| --- | --- | --- |
| LS.1 The workload and its floors | M7, C.1 | The mail workload, its generator, its floors, and its driver |
| LS.2 A reached bound is a stated refusal | LS.1 | The budget detail of an outcome and of a read's refusal |
| LS.3 A request loads what it reads | LS.1 | How the server host builds the state a read or an event is evaluated on |
| LS.4 Windows and lookups from indexes | LS.3 | The indexes the compiler declares, and the evaluator's seeks |
| LS.5 A lookup in a handler, and the newest row for each value | LS.4 | The handler's keyed lookup, and the grouped window |
| LS.6 Text search from the index | LS.5 | The text index of a compiled `searchText` |
| LS.7 Bulk writes | LS.2, LS.5 | What one event carries, and the commit of a large batch |
| LS.8 Memory | LS.6 | The space's memory budget and what a loaded relation holds |
| LS.9 Text values | LS.7 | The size of a value on the wire and in a run |
| LS.10 Disk | LS.6, LS.7 | What the log holds for a large argument, and the index's detail |

LS.4, LS.5, and LS.6 each change the evaluator and run one after another.
LS.7, LS.8, and LS.10 own different directories of the store, and LS.10
changes the text index after LS.6 has.

### LS.1 The workload and its floors

- [ ] **Goal.** The "A mirrored store" workload: its pattern in the
      language, a generator that writes a store of a stated size from a
      seed, the floors F30 to F37 of
      [M0.7](m0-controls-and-floors.md), and a driver that prints one
      figure for each row of the large-store targets at each of the five
      sizes, in the core and through a row client.
- **Read first.** The large-store targets, TGT-14, TGT-33, TGT-42.
- **Files owned.** `runtime/core/workloads/mail/`.
- **Rules.** The store is synthetic. No connector's store is read, and
  nothing derived from one is committed. The driver writes every row
  through the pattern's verbs.
- **Tests.** T-TGT-12, T-TGT-14.

### LS.2 A reached bound is a stated refusal

- [ ] **Goal.** An event larger than one event may be, a commit larger
      than one commit may be, and a read or a run that passes a bound are
      each refused with the bound's name and its value, to a caller who
      may learn it, and the space answers the next request.
- **Read first.** Invocation and outcomes: "What an outcome holds".
  LABEL-33, LABEL-34.
- **Files owned.** The budget detail in `runtime/core/store/src/schema/`,
  the refusal message in `runtime/core/protocol/`, and their codecs in
  `runtime/client/src/protocol/`.
- **Tests.** T-CALL-8, T-READ-4.

### LS.3 A request loads what it reads

- [ ] **Goal.** A read is evaluated on the relations its view's inputs
      name, and an event on the relations its handler's effect summary
      names. Reading one stored number, and an event that touches one
      relation, cost the same at every size of every other relation.
- **Read first.** STORE-38, CORE-104, PLAN-89.
- **Files owned.** `runtime/core/server/src/directory/application/`.
- **Rules.** A setting of the server makes it evaluate each read, and run
  each event's handler, a second time on every relation. The server stops
  with both results where the frame a read would send, or the changes and
  the outcome an event would commit, differ between the two. The suites of
  the server and of the command-line client pass with the setting. Where
  the inputs of a view, or the effect summary of a handler, do not state
  every relation the request can read, the request loads every relation,
  and each such case has a test that names it.
- **Tests.** T-TGT-3 at the five sizes for a read of a count and for an
  event that reads no collection.

### LS.4 Windows and lookups from indexes

- [ ] **Goal.** The compiler declares an index for each recognized window
      and each equality filter, and the evaluator answers them by seeks in
      a relation that is not loaded.
- **Read first.** STORE-6, STORE-38, VIEW-14 to VIEW-18, the lowering
  table.
- **Files owned.** `runtime/core/compiler/src/` for the declared indexes,
  `runtime/core/exec/src/eval/indexed.rs`.
- **Tests.** T-STORE-9 and T-VIEW-5 at the five sizes, T-TGT-14, T-PLAN-25,
  and the windows by a key of T-VIEW-26.

### LS.5 A lookup in a handler, and the newest row for each value

- [ ] **Goal.** A `find` by a field's value in a handler is one seek, and
      the newest row for each value of a field is a window whose work is
      the window's count.
- **Read first.** LANG-38, LANG-39, CORE-103, VIEW-29, VIEW-30.
- **Files owned.** `runtime/core/exec/src/runtime/machine/` for the
  handler's lookup, and the grouped window in `runtime/core/exec/src/eval/`,
  which LS.4 has finished with.
- **Tests.** T-LANG-8 at the five sizes, T-VIEW-23, T-LANG-27, T-CORE-18,
  and the first rows of T-VIEW-26.

### LS.6 Text search from the index

- [ ] **Goal.** A compiled `searchText` reads the text index its call site
      declares, at every size.
- **Read first.** SEARCH-14 to SEARCH-22, SEARCH-43 to SEARCH-46.
- **Files owned.** `runtime/core/store/src/search/`,
  `runtime/core/exec/src/eval/` for text search, and the compiler's
  declaration of the index. LS.4 and LS.5 have finished with the last
  two.
- **Tests.** The search rows of T-TGT-14, T-SEARCH-18 but for its memory
  budget, T-SEARCH-19, and T-SEARCH-20.

### LS.7 Bulk writes

- [ ] **Goal.** One event carries 1,000 rows or 8 MB, and a client that
      sends such events one after another writes at the rate the target
      states, with the last tenth of the rows written at no less than half
      the rate of the first.
- **Read first.** STORE-26, STORE-28, SERVER-2, SERVER-24, CORE-74.
- **Files owned.** `runtime/core/store/src/sequencer/`,
  `runtime/core/store/src/binding/` for the size of one commit.
- **Tests.** The bulk rows of T-TGT-14, T-STORE-27, and the fuel of
  T-CORE-19.

### LS.8 Memory

- [ ] **Goal.** The memory the server holds for a space is bounded by what
      its sessions read. A relation past the budget is not loaded, and a
      large value is read when a request reads it.
- **Read first.** STORE-38 to STORE-42, STORE-76, SERVER-30.
- **Files owned.** `runtime/core/store/src/image/` and
  `runtime/core/store/src/park/`.
- **Tests.** The memory row of T-TGT-14, T-STORE-28, and the memory budget
  of T-SEARCH-18.

### LS.9 Text values

- [ ] **Goal.** A text value of 1 MiB is written, stored, read, and
      searched.
- **Read first.** CORE-24, CORE-72, STORE-76, CONN-9.
- **Files owned.** `runtime/core/protocol/src/wire.rs`.
- **Tests.** T-SERVER-4 with a value of 1 MiB, and the value size of
  T-CORE-19.

### LS.10 Disk

- [ ] **Goal.** The space's files are at most three times the text they
      hold, or up to five where the record states what the larger size
      buys.
- **Read first.** STORE-33, STORE-64, STORE-76, SEARCH-14.
- **Files owned.** `runtime/core/store/src/log/`, and the text index's
  detail in `runtime/core/store/src/search/`, which LS.6 has finished
  with.
- **Tests.** The disk row of T-TGT-14, and T-STORE-29.

## Gate

- Every large-store target holds at 215,000 and at 1,000,000 messages.
  Every figure's ratio under TGT-42 is at most two, apart from the text
  search, which holds twice its floor at each size.
- Every test this lane names passes, and the suites that passed before
  the lane still pass.
- No guarantee was relaxed to hold a target: labels and policy checks are
  enforced on every path, an event is confirmed after its sync, and replay
  from the log gives the same state.
- The record names each target that is missed, with its figure.
