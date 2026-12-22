---
status: historical
created: 2026-12-21
archived: 2026-12-22
reason: "Executed plan for the Topic 4786 runtime and compiler changes submitted for review."
---

# Live collections and queries through instance references

[Topic 4786](http://top/4786) describes what gets in the way of composing a
tracker from two independently maintained providers. A tracker should be able
to declare `activity: Activity[]` and `detail: (page: Page) => Detail` in the
interface of its board, bind an instance address, and derive a view from
`board.activity.slice(0, 20)` and `board.detail(page)`. A provider can move an
expression into a local variable without requiring any consumer edits. A
consumer can use a named query when the provider offers one or just write an
ordinary array expression. Neither author has to choose a storage layout for
the other.

The [acceptance report](../development/live-instance-composition.md) records
the tracker runs, source revisions, measurements and limits of the changes
submitted for review.

## Contract

- Match the exported names, parameter types and requested result fields.
  Resolve fields in the provider's schema before translating into the
  consumer's schema. A collection can come from a single array value or a
  sequence of keyed rows. Preserve the provider's order, repetitions and row
  identity through projection. A scalar still requires exactly one value.
- An unbound optional input is absent. A bound, readable collection with no
  matches is empty. An incompatible required input fails to bind. A denied
  direct read returns a refusal (XSPACE-1). After revocation, recompute a
  derived view with its source unavailable (XSPACE-51). Neither result can
  be served as an empty answer or as the last readable answer.
- Evaluate reads under the caller's authority. Keep labels on membership,
  order, fields and references through projection, including across spaces.
  Use the same plan verification and execution in pattern tests and the
  server. Keep application logic in the plan. The first deployment boundary
  is two spaces on one server. A different authority needs the existing
  remote read protocol and cannot be treated as a local address.
- Follow [DATA-52](../../specs/compiled-row-runtime/05-data-model.md) and
  [XSPACE-40 through XSPACE-48](../../specs/compiled-row-runtime/12-across-spaces-and-servers.md).
  Send arguments, predicates, required fields and bounds to the source where
  the plan can preserve semantics. Report a missing index at binding time.
  Count rows read, records returned and bytes transferred for fixed matches
  as unrelated data grows. A small result alone proves little about cost.

## Delivery order

Each numbered step gets a focused review and pull request. Independent
compiler and CLI changes can proceed while CI runs. A dependent change uses
the preceding contract as its base. For every step, run the affected tests
and workspace checks, review the diff against its base, answer review
comments and verify CI on the final commit.

1. [x] **Forward optional verb fields** (finding 4). Use the handler's
   distinction between an omitted field and a field containing an optional
   value when lowering a child verb and its event bindings. Dispatch the
   tracker's status event both with and without a note. Exercise captured
   values, a missing required field and a wrong field type. Keep malformed
   plans subject to independent verification.
2. [x] **Narrow and store instance references** (finding 5). Carry the
   nonempty type from a guard to `myRole`, including a local alias. Diagnose
   unsafe reads in source. Exercise a mutable per-space reference, initial
   binding, replacement by a handler and the optional, initially absent
   case. Compare with a reference in a table row.
3. [x] **Mount a child for each static list item** (finding 6). Separate
   lookup of the source application site from allocation of each unrolled
   occurrence. Give each child stable state and event targets across renders.
   Exercise the four tracker tabs, repeated values, nested maps and
   independent edits to session state.
4. [x] **Bind typed instance addresses** (finding 2). Share slot resolution
   between creation and rebinding. Resolve a string as an address only in an
   instance slot, including an optional slot. Validate authority, target and
   interface before committing a durable binding. Cover local and cross-space
   references, initially absent slots, replacement, a rejected replacement
   that leaves the old binding intact, restart and a live subscription.
   Keep ordinary text and existing binding forms working.
5. [x] **Call provider queries from derived views** (finding 1). Lower
   callable interface members to verified query contracts. Bind arguments
   and result projections by name and type, distinguishing queries from
   verbs. Reuse source query planning, track both argument and provider
   changes and invalidate stale dependencies on rebind, upgrade and access
   changes. Exercise a record parameter and result with Topics detail and
   filtered collections with the GitHub store. Test incompatible signatures,
   separate readers, empty results and index costs.
6. [x] **Read arrays independent of representation** (finding 1). Resolve
   both provider layouts to the same consumer type. Share result projection
   with queries. Check flattened rows, record-valued rows, subsets, duplicate
   values, additions, removals and reordering. Push safe filter, projection
   and slice operations into the source plan. Keep operations in order when
   moving a bound across a filter would change the answer. Compare results
   and source work with an explicit query.
7. [x] **Bound compiler work on shared derivations** (findings 3 and 6).
   Reduce repeated copying and charging of unrelated preamble work in
   exports and list pipelines. Keep a finite limit on actual expansion.
   Compare inline and shared helpers, many unrelated exports and a genuinely
   expensive case. Check that shallow, marker-heavy input and deep nesting
   have distinct diagnostics. Document how to split a large view.
8. [x] **Use names in CLI values** (finding 7). Carry field names through
   nested records and arrays in descriptions and calls. Offer readable
   literal unions on output while retaining the numeric representation for
   scripts. Exercise a Topics file call, a connector batch, conflicting
   inputs and round trips. Document the choice in the CLI manual.
9. [x] **Prove the composed tracker and publish results.** Run the matrix
   below against the combined changes. Keep regression tests for the
   provider layouts and update the author guide. Record the revisions,
   commands, observations, costs and remaining boundaries in the topic,
   link the pull requests and archive this plan.

## Acceptance workloads

Use isolated spaces, synthetic data and a disposable identity. Start with
these revisions and record any edits to the consumer separately from the
providers. A fixture that exposes a single array cannot stand in for a keyed
provider.

- [Tracker at 7f03e9ab](https://github.com/commonfabric/labs/tree/7f03e9ab066da41ac180a11eb03b281e2a22bbcd/patterns/apps/m1-tracker)
- [Topics at 44f1fd54](https://github.com/commonfabric/labs/tree/44f1fd54e7e10bc7909d8e5de5d98cf3e91344d2/patterns/apps/topics)
- [GitHub store at 346aff08](https://github.com/commonfabric/cfs/tree/346aff08ba744ef634b6196d2c0059ced32c012d/src/patterns/cf-github-store)

Run these scenarios with the same provider sources across both binding paths.

- Bind the repository's Topics board to the tracker. File, comment on and
  reorder topics. Follow the activity window and switch the selected detail
  page. Check that the dashboard changes without another bind or a copy
  into a consumer table.
- Populate the GitHub store for two readers. Read `pullRequests` and a
  parameterized subset. Change a pull request and switch repositories.
  Compare the rows with direct reads as each reader, including after access
  changes. Repeat with a larger set of unrelated rows.
- Exercise both CLI binding paths and the handler path. Restart the server,
  replace the provider, revoke access and check a fresh read and an existing
  subscription. Include a missing optional board, a valid empty provider and
  an incompatible one. Check the same views in the native pattern runner.
