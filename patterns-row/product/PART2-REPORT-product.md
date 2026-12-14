# Wave 69d — Product patterns

Base `compiled-row/v2` at `00c94d74d0`. Of 22 source modules, **1 is
rebuilt-passing, 21 are blocked and 0 are rebuilt-failing**. One of 22 test
modules has a complete native counterpart. **3 native tests passed, 0 failed.**
All other original behaviors and tests remain required under LANG-78 and LIFE-39
through LIFE-44. No partial port or diagnostic probe ships.

## Source and test map

The first two tables use paths relative to `patterns/product/primitives/` and
`patterns/product/collection-naming/` respectively. The last table uses paths
relative to `patterns/product/`. The test column gives the original sibling and
its count of `assert` declarations, or `it` cases for the two plain TypeScript
suites. Status applies to both columns. Pass/fail counts refer only to retained
`cf-row test` cases. A blocked 0/0 means there is no runnable counterpart. A
dash means no additional test file. Follow the linked requirement IDs for exact
diagnostics.

### Primitives

| Source                          | Original test                                 | Status          | Pass/fail | Evidence and required behavior                                                                                                                                                                  |
| ------------------------------- | --------------------------------------------- | --------------- | --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `counter.tsx`                   | `counter.test.tsx` (15)                       | rebuilt-passing | 3/0       | [LANG-59](#counter). Defaults, separate instances, stepping, clamping, reset, flags and names.                                                                                                  |
| `check-list.tsx`                | `check-list.test.tsx` (27)                    | blocked         | 0/0       | [LIFE-81](#row-controls). Held references survive toggles. Removing a seeded row must change the parent list. Keep quantity defaults, summary, counts, clear and blank Add.                     |
| `option-picker.tsx`             | `option-picker.test.tsx` (11)                 | blocked         | 0/0       | [LANG-109](#selection). Keep the actual dropdown, leading None option, ordered items, write-through, rejected choice, clear and name.                                                           |
| `dice-roller.tsx`               | `dice-roller.test.tsx` (10)                   | blocked         | 0/0       | [LANG-33](#randomness). Integer rolls, coin and d6 bounds, one-shot d20 override, original side count, caption and name.                                                                        |
| `amount-ledger.tsx`             | `amount-ledger.test.tsx` (39)                 | blocked         | 0/0       | [LIFE-81](#row-controls) and [LIFE-78](#creation-and-rendering). Cent rounding, rendered totals and budget branches, blank inputs, parent writes and second identical Milk removal by identity. |
| `bills-this-month.tsx`          | `bills-this-month.test.tsx` (26)              | blocked         | 0/0       | [LIFE-78](#creation-and-rendering). Gas, category and name matches, unrelated and ordinary rows, shared brands, short and tokenless names, amounts and empty message.                           |
| `budget-vs-actual.tsx`          | `budget-vs-actual.test.tsx` (18)              | blocked         | 0/0       | [LIFE-78](#creation-and-rendering). Exact, normalized and alias matches, combined budgets, unmatched prototype names and displayed order after replacing spend.                                 |
| `spend-by-category.tsx`         | `spend-by-category.test.tsx` (18)             | blocked         | 0/0       | [PLAN-61](#grouping) and [LIFE-78](#creation-and-rendering). Filter income before currency validation, change inclusion live, reorder after replacement and show mixed-currency errors.         |
| `sortable-table.tsx`            | `sortable-table.test.tsx` (27)                | blocked         | 0/0       | [LANG-75](#sorting) and [LIFE-78](#creation-and-rendering). Numeric and text order, reversing, unknown column, added row, real header clicks, empty state and stored order.                     |
| `source-row-count.tsx`          | `source-row-count.test.tsx` (27)              | blocked         | 0/0       | [LANG-108](#sqlite). One aggregate over all rows with all contributing labels. Preserve predicates, empty tables, forwarded inputs, rendering and table/column errors.                          |
| `ledger-month-transactions.tsx` | `ledger-month-transactions.test.tsx` (30)     | blocked         | 0/0       | [LANG-108](#sqlite). Preserve the database's local month, `deleted = 0`, newest 500, status, pending, empty state and wrong-schema failure.                                                     |
| `mailbox-month-headers.tsx`     | `mailbox-month-headers.test.tsx` (32)         | blocked         | 0/0       | [LANG-108](#sqlite). Header-only projection, sender join, timestamp fallback, `deleted_at IS NULL`, local month, negative limit, rendering and missing subject error.                           |
| ↳ same source                   | `mailbox-month-headers-ceiling.test.tsx` (12) | blocked         | 0/0       | [LANG-108](#sqlite). Seed 600 messages. Requests for 100000, 500 and 3 must return 500, 500 and 3 newest rows with the exact boundary subjects.                                                 |
| `demo/atoms-demo.tsx`           | `demo/atoms-demo.test.tsx` (4)                | blocked         | 0/0       | [PLAN-12](#composition). Requires all six real children, two independent scores (3 and 10) and both totals of 2 read through the embedded dice.                                                 |

### Collection naming

| Source              | Original test                  | Status  | Pass/fail | Evidence and required behavior                                                                                                                                                           |
| ------------------- | ------------------------------ | ------- | --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `allocator.ts`      | `allocator.test.ts` (23 cases) | blocked | 0/0       | [LANG-70](#allocation-and-membership). Standalone import, canonical decimals beyond safe integers, foreign keys, absent map, one callback per create and identity-preserving assignment. |
| `naming.ts`         | `naming.test.tsx` (12)         | blocked | 0/0       | [LANG-85](#allocation-and-membership). Reverse lookup, stale reruns, foreign keys, assigned, named and pending results and member dispatch.                                              |
| `mentionable.ts`    | —                              | blocked | —         | [LANG-62](#references-editor-and-verb-results). Board and render tests require bounded projections that retain the live piece.                                                           |
| `item.tsx`          | `render-shape.test.tsx` (3)    | blocked | 0/0       | [LANG-109](#references-editor-and-verb-results). Two real populated mention targets on the editor, session draft, atomic save, cancellation and cold/double-open guards.                 |
| `board.tsx`         | `board.test.tsx` (44)          | blocked | 0/0       | [LANG-100](#references-editor-and-verb-results). Preserve create/backfill results, non-expansion, malformed external positions, all three required rejections and absence of writes.     |
| ↳ naming with Topic | `topics-shape.test.tsx` (10)   | blocked | 0/0       | [PLAN-91](#topic). Requires real Topic creation, backfill, narrow index, reference lookup and own name.                                                                                  |

### Lobby and workbench

| Source                     | Original test                             | Status  | Pass/fail | Evidence and required behavior                                                                                                                                                                                    |
| -------------------------- | ----------------------------------------- | ------- | --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lobby/lobby.tsx`          | `lobby/lobby.test.tsx` (19)               | blocked | 0/0       | [LABEL-25](#trusted-writes). Profile wish, live identity and assertion links, distinct same-name profiles, blank rejection, idempotent join, bootstrap, last-admin guard, reopening and profile-free public rows. |
| ↳ same source              | `lobby/multi-user.test.tsx` (7)           | blocked | 0/0       | [LABEL-25](#trusted-writes). Alice and Bob see the same roster. Deny removal before promotion, then allow it and remove Alice's role.                                                                             |
| `workbench/session-key.ts` | `workbench/session-key.test.ts` (3 cases) | blocked | 0/0       | [T-LANG-3](#connector-keys). Compare nine identities to the connector itself, distinguish slash placement and check the different NUL behavior.                                                                   |
| `workbench/sessions.ts`    | —                                         | blocked | —         | [T-LANG-3](#connector-keys). Viewer-owned attachment and start records, concurrent idempotent membership, confirmation through native ID or `startedAs`, detach and reattach.                                     |
| `workbench/start.ts`       | —                                         | blocked | —         | [LANG-33](#randomness). Connector-compatible UUID, guarded start, command envelope and withdrawal through the authorized queue writer.                                                                            |

## Counter

[Counter](primitives/counter/main.tsx) exports the display name as `name` and
uses `undefined` for absent limits (LANG-17, LANG-96–98). Its state fields use
the space scope and verbs require writer access. Passing a parent field binds it
by reference (LANG-59). The label is read only by the view and name. The
[test module](primitives/counter/main.test.tsx) covers the following.

- `bounds` maps all 15 original assertions in order. The same two instances
  remain live across the whole sequence, including both attempts to step past a
  bound.
- `buttons` activates all three rendered controls, observes the result across
  principals and requires a policy refusal and unchanged value on a reader
  write.
- `oneSided` checks each missing bound independently and resets against a
  negative maximum.

## Native diagnostics and systemic gaps

These are reduced probe locations, separate from original source locations.
Bracketed rules come from compiler diagnostics. Requirement IDs in prose
identify the relevant contract, including exclusions and gaps without a
dedicated requirement. Runner setup and step failures have no compiler rule.
Probes stop at the indicated gap and do not establish parity for later steps.

### Row controls

LANG-53, LANG-59, LANG-93 and LIFE-81/83 require the identity of the rendered
row. After a successful add, both actual button activations failed.

```text
check-list/main.test.tsx:8:5 a.presses(button("Remove"))
nested view needs a separate projection
amount-ledger/main.test.tsx:6:95 owner.presses(button("Remove"))
nested view needs a separate projection
```

An exported remove verb would miss the row binding and duplicate-row checks.

### Creation and rendering

LANG-8/9/59 and LIFE-78–81. The compiler accepted typed projections. Native test
setup rejected these creation values at `main.test.tsx:1:1`, including value
records declared with type aliases. Each fixture's name precedes its diagnostic.

```text
amount-ledger
invalid value {"amount":4.0,"label":"Bread"} for TypeId(3)
bills-this-month
invalid value {"sender":"billing@example.com","subject":"Gas bill"} for TypeId(2)
budget-vs-actual
invalid value {"budget":100.0,"category":"foodanddrink"} for TypeId(3)
spend-by-category
invalid value {"amount":20.0,"category_primary":"FOOD","iso_currency_code":"USD"} for TypeId(3)
sortable-table
invalid value [{"label":"Category","numeric":false},{"label":"Cost","numeric":true}] for TypeId(3)
```

Reading `gas[UI]` or `normalized[UI]` with `sees` also failed with
`main.test.tsx:6:22 [LIFE-78] expected an instance export`. LANG-52 and
LIFE-79/81/83 distinguish exported data from rendered output. Checking only
numbers would miss missing text, wrong ordering and incorrect component props.

### Selection

LANG-55/56/109 and LIFE-81. With a writable selection, the compiler rejects the
required `cf-select` items containing the placeholder and mapped options. A
native select with mapped options also failed verification.

```text
main.tsx:38:40 [Type error] invalid attribute items
main.tsx:1:1 [PLAN-7] invalid executable: Invalid(QueryOperatorType)
```

### Randomness

LANG-33 and T-LANG-3. The event's seeded random source must replay on retry.
Even an isolated assignment of `ctx.random()` fails. The face-count helper also
fails at `Number.isFinite(faces)`.

```text
dice-roller/main.tsx:17:10 [PLAN-35] use a constant scalar capture
dice-roller/main.tsx:22:24 [PLAN-4] call a resolved helper
isolated random draw, main.tsx:10:13 [PLAN-4] call a resolved helper
workbench/start.ts:9:24 [PLAN-4] call a resolved helper
```

### Grouping

LANG-45/116, T-LANG-3 and PLAN-61. Returning `[...totals.values()]` from the
spending helper failed with `main.tsx:1:1 [PLAN-61] expected an array element`.
A separate filter and sum reached the creation failure above.

### Sorting

LANG-75 and the standard library exclude `localeCompare`. Code point order can
change the resulting order. LANG-55/109 also require registered components.

```text
main.tsx:4:10 [Unresolved type] unsupported member localeCompare for String
main.tsx:4:25 [Type error] unregistered component
```

Both `cf-table` and `cf-empty-state` gave the second diagnostic independently. A
native header projection reached the column creation failure above.

### SQLite

LANG-29, LANG-65/66, LANG-108, PLAN-5 and LIFE-78/83. All three readers require
a real labeled database handle. The first error applies to all three. The
fixture constructors fail independently. There is no specific SQLite authoring
requirement in module 02.

```text
main.tsx:1:1 [Unresolved type] no authoring export SqliteDb
main.tsx:1:1 [Unresolved type] no authoring export sqliteDatabase
main.tsx:1:1 [Unresolved type] no authoring export table
```

Arrays supplied by a test would lose SQL error behavior, database time,
projection boundaries and the labels on aggregate reads.

### Composition

LANG-54/59 and PLAN-12. A host applying two dice at separate JSX sites and the
counter with literal configuration hit these independent diagnostics.

```text
demo-probe.tsx:21:7 [PLAN-12] indistinguishable applications, use separate declarations
demo-probe.tsx:1:1 [PLAN-61] pass a field for child handler state
```

The second occurs for `step={5} min={0}`. A reduced counter-only host with a
bound score, a step field and optional minimum compiled and read the two initial
scores successfully. This does not cover the demo's other children or prove
nested button delivery.

### Allocation and membership

LANG-70/105 and LIFE-78/83. Passing the create callback to
`createNamed(s.names, (allocated) => …)` failed. The contract requires one call
and an atomic binding of the same member under the allocated name. A numeric
sequence would lose distinct names beyond the safe integer range.

```text
allocator.ts:29:24 [PLAN-61] unsupported expression, use a scalar or a resolved helper
```

LANG-100 excludes open-ended records. A typed names relation with a member
reference also failed while iterating `Members<Member>` to invoke
`member.recordName` (LANG-35/62/85, T-LANG-12).

```text
naming.ts:3:23 [Unresolved type] unsupported type Record; write a concrete type
naming.ts:1:1 [PLAN-61] expected an array
```

### References, editor and verb results

LANG-10/45/62 and LIFE-79/83. Projecting the member itself as `piece` alongside
name, title and short name failed for `Member[]` and `Members<Member>`,
respectively. A helper compiled, but after filing a row the runner failed
reading the projection with the third message.

```text
mentionable.ts:1:1 [PLAN-61] read a named scalar field
mentionable.ts:1:1 [PLAN-61] project the member from its instance input
unsupported export Record({"name": Optional(String), "shortName": Optional(String), "title": Optional(String)})
```

LANG-52/95/109 and LIFE-81. Each editor binding was checked independently. The
item must pass both live references and the populated completion list to
`cf-code-editor`.

```text
item.tsx:6:46 [Type error] invalid attribute $mentionable
item.tsx:6:46 [Type error] invalid attribute $references
```

LANG-41/100 and LIFE-79/83. The board's create handler must return
`{ item, name: item.shortName }` and backfill must return the assigned list. The
handler type accepts only unit. Neither a later lookup nor a test-only verb can
guarantee the result of the original call.

```text
board.tsx:10:3 [Type error] Record is not assignable to Unit
```

### Topic

LANG-108, PLAN-91 and LIFE-78. The test needs a real member in its bundle. The
row Topics directory has `main.ts` and `ui.tsx` but no `topic.tsx`. A production
dependency from product to apps also violates category order.

```text
topics-shape.test.tsx:2:19 outside bundle `../../apps/topics/topic.tsx`
```

### Trusted writes

LANG-26–30, LABEL-25, CLIENT-65 and LIFE-41/81. Even the boolean policy field
alone fails when bound to `typeof commitTrustedLobbyAction`,
`"TrustedLobbyAction"` and `"TrustedLobbySurface"`. Both lobby tests need the
reviewed gesture, the active participant's live profile, and the `lobby-admin`
integrity floor and endorsement on the registry. A role check alone cannot
establish that evidence.

```text
main.tsx:11:20 [Unresolved type] write a supported TrustedActionWrite type with its arguments
```

### Connector keys

LANG-3/10/70/77, T-LANG-3 and LIFE-78. The connector's external key requires
percent-encoding each trimmed part separately, with the source lowercased. A
row's identity must remain a runtime reference. Encoded strings cannot replace
those references. The native test import surface also excludes the independent
connector implementation used by the original oracle.

```text
session-key.ts:4:13 [Unresolved type] unresolved name encodeURIComponent
sessions.ts:17:8 [Unresolved type] unresolved name encodeURIComponent
```

## Verification

- `deno task check-row-patterns` verified 10 entries and 22 plans, including
  Counter's single plan. The task calls `cargo run`. A temporary launcher
  forwarded its compiler arguments directly to the supplied
  `compiled-row-v2/runtime/core/target/debug/commonfabric-compiler` to avoid a
  Rust rebuild. The checks and their input files were unchanged.
- From the same debug directory, `cf-row test --json` on
  `patterns-row/product/primitives/counter/main.test.tsx` passed 3/3 with
  seed 0. The plain evaluator exercised five button presses on the same source
  and checked the parent value, name and disabled states each time.
- Host boundary, pattern tiers and append-only baselines passed against the
  checkout. No browser or deployment verification ran.
