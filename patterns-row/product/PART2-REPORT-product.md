# Wave 73a — Product patterns

Base `compiled-row/v2` at `fc32b89aa3`. Of 22 source modules, **5 are
rebuilt-passing, 17 are blocked and 0 are rebuilt-failing**. Five of 22 test
modules have native counterparts. **18 native tests passed, 0 failed.**

Four of the eight primitives in this wave pass 15 native cases covering 102
original assertions. Counter contributes the other three cases and 15 original
assertions. The four blocked primitives account for 68 original assertions.
Their prototypes are excluded. Other categories retain the Wave 69d assessment.
All outstanding behavior remains required under LANG-78 and LIFE-39 through
LIFE-44.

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

| Source                          | Original test                                 | Status          | Pass/fail | Evidence and required behavior                                                                                                                                         |
| ------------------------------- | --------------------------------------------- | --------------- | --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `counter.tsx`                   | `counter.test.tsx` (15)                       | rebuilt-passing | 3/0       | [LANG-59](#counter). Defaults, separate instances, stepping, clamping, reset, flags and names.                                                                         |
| `check-list.tsx`                | `check-list.test.tsx` (27)                    | rebuilt-passing | 3/0       | [Checklist](#checklist). Held references, seeded and external rows, quantities, counts, summary, clearing, drafts and reader refusals.                                 |
| `option-picker.tsx`             | `option-picker.test.tsx` (11)                 | blocked         | 0/0       | [LANG-109](#selection). Keep the actual dropdown, leading None option, ordered items, write-through, rejected choice, clear and name.                                  |
| `dice-roller.tsx`               | `dice-roller.test.tsx` (10)                   | blocked         | 0/0       | [LANG-33](#randomness). Integer rolls, coin and d6 bounds, one-shot d20 override, original side count, caption and name.                                               |
| `amount-ledger.tsx`             | `amount-ledger.test.tsx` (39)                 | rebuilt-passing | 5/0       | [Amount ledger](#amount-ledger). Rounded rows, totals, budget branches, seeded and external writes, duplicate identity and reader refusals.                            |
| `bills-this-month.tsx`          | `bills-this-month.test.tsx` (26)              | blocked         | 0/0       | [LANG-109](#bills-this-month). The empty-state message prop is required alongside payment matching, amounts and counts.                                                |
| `budget-vs-actual.tsx`          | `budget-vs-actual.test.tsx` (18)              | rebuilt-passing | 4/0       | [Budget vs actual](#financial-reports). Exact, normalized and alias matches, grouped budgets, unmatched names and displayed order after replacing spending.            |
| `spend-by-category.tsx`         | `spend-by-category.test.tsx` (18)             | rebuilt-passing | 3/0       | [Spend by category](#financial-reports). Income filtering, currency validation, live replacement, displayed order, mixed-currency alert and group totals.              |
| `sortable-table.tsx`            | `sortable-table.test.tsx` (27)                | blocked         | 0/0       | [LANG-75](#sorting). Numeric and text order, reversal, unknown column, added row, real header clicks, empty state and stored order.                                    |
| `source-row-count.tsx`          | `source-row-count.test.tsx` (27)              | blocked         | 0/0       | [LANG-108](#sqlite). One aggregate over all rows with all contributing labels. Preserve predicates, empty tables, forwarded inputs, rendering and table/column errors. |
| `ledger-month-transactions.tsx` | `ledger-month-transactions.test.tsx` (30)     | blocked         | 0/0       | [LANG-108](#sqlite). Preserve the database's local month, `deleted = 0`, newest 500, status, pending, empty state and wrong-schema failure.                            |
| `mailbox-month-headers.tsx`     | `mailbox-month-headers.test.tsx` (32)         | blocked         | 0/0       | [LANG-108](#sqlite). Header-only projection, sender join, timestamp fallback, `deleted_at IS NULL`, local month, negative limit, rendering and missing subject error.  |
| ↳ same source                   | `mailbox-month-headers-ceiling.test.tsx` (12) | blocked         | 0/0       | [LANG-108](#sqlite). Seed 600 messages. Requests for 100000, 500 and 3 must return 500, 500 and 3 newest rows with the exact boundary subjects.                        |
| `demo/atoms-demo.tsx`           | `demo/atoms-demo.test.tsx` (4)                | blocked         | 0/0       | [PLAN-4](#composition). Six real children, independent scores of 3 and 10 and both totals of 2 from the embedded dice.                                                 |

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

## Collection inputs and native tests

Each new primitive has one implementation and two entry points. Use `main.tsx`
for an independent instance with empty defaults. Import `bound.tsx` when the
caller supplies a live collection (LANG-59). A defaulted collection takes
initial values. Passing a parent collection to that slot in JSX produces
`parent.tsx:1:1 [PLAN-7] invalid executable: Invalid(InvalidBinding)`. The
required collection in the bound form accepts the reference.

The native tests exercise the bound form with caller-supplied collection
handles. They read the input collection through its projections after each
write. The runner visits list rows within the selected instance. It skips child
applications when matching controls, so selecting a child button from the parent
gives `control not found; received []`. Separate parent checks are described
under [Verification](#verification).

An empty `fills(control(role, text), "")` on a node without an input binding
requires a unique visible match in the active template. The runner derives the
name from the rendered children and normalizes whitespace. The list assertions
match the entire text in order. These steps issue no write. Shared writes
require writer access. Drafts and selected references are session-scoped. Absent
state uses `undefined` (LANG-96–98).

### Checklist

[Tests](primitives/check-list/main.test.tsx) for
[CheckList](primitives/check-list/main.tsx) and its
[bound form](primitives/check-list/bound.tsx) cover 27 original assertions.

- `held` covers assertions 1–21. The edit selection stores the live row. Toggle
  reads the held reference three times. Clear removes completed rows. The test
  then removes the remaining selection, checks rendered counts and name, presses
  Remove and submits an empty draft.
- `seeded` covers 22–27. Removing Set table leaves Buy bread in the supplied
  collection. Removing Passport by reference leaves Tickets in a second one.
- `edits` also checks isolated drafts, duplicate titles, editing after another
  writer removes a row, checkbox and clear controls and reader refusals. Edit
  selects the row before its title and optional quantity accept changes.

### Amount ledger

[Tests](primitives/amount-ledger/main.test.tsx) for
[AmountLedger](primitives/amount-ledger/main.tsx) and its
[bound form](primitives/amount-ledger/bound.tsx) cover 39 original assertions.

- `budget` covers 1–17 and 21–26, including both rendered budget branches, blank
  additions, verb and button removal, and the sum of 0.1 and 0.2.
- `rounding` covers 18–20. The compiler reports
  `main.tsx:1:1 unsupported method toFixed on Number`. Formatting uses rounded
  cents. A seeded 0.015 displays as $0.02 in both the row and total.
- `seeded` covers 27–35, checking the supplied rows and totals after removing
  Bread by button and by reference.
- `duplicate` covers 36–39. Each session retains its latest addition as a row
  reference. After pressing the second Milk row's Remove button the first
  reference is at position zero and the second is absent.
- `drafts` also checks currency, rounding on entry, form clearing, independent
  inputs and reader refusals.

### Financial reports

A caller may designate a `source` principal to refresh inputs on the same
instance. The source must also have writer access. With no source the reports
refuse refreshes even from the owner. The views have no write controls. The
reports group rows by selecting the first row of each group by identity, then
aggregate matching rows. This can scan the input once per group.

- [Budget vs actual](primitives/budget-vs-actual/main.tsx)
  ([bound](primitives/budget-vs-actual/bound.tsx),
  [tests](primitives/budget-vs-actual/main.test.tsx)). Of 18 original
  assertions, `aliases` covers 1–9 including rendered order before and after
  replacement, `unmatched` covers 10–11 and 18 including both prototype names,
  and `kinds` covers 12–17 including the combined alias caption. `access` checks
  disabled aliases and refused updates.
- [Spend by category](primitives/spend-by-category/main.tsx)
  ([bound](primitives/spend-by-category/bound.tsx),
  [tests](primitives/spend-by-category/main.test.tsx)). Of 18 original
  assertions, `included` covers 1–10 including live income inclusion and the
  rendered order after replacement. `currencies` covers 11–18 including the
  visible alert and excluded foreign income. `groups` checks repeated
  categories, empty names, missing currencies, ties and refused writes.

## Native diagnostics and systemic gaps

Locations refer to reduced probes. The rule and message come from the native
compiler. Each blocked item still requires all of its original assertions.

### Bills this month

The runner accepts the original ordinary and gas header and transaction
fixtures, including omitted optional fields. Assertion 5 reads the `message`
property of `cf-empty-state` for the ordinary transaction. A paragraph with the
same text cannot satisfy that component assertion.

```text
main.tsx:15:10 [Type error] unregistered component
<cf-empty-state message="Nothing this month reads as a bill."/>
```

The vendor and email classification probe passed with a paragraph. Scored
pairing, shared brands, short and tokenless names, and all rendered amounts
still require the complete suite.

### Selection

LANG-55/56/109 and LIFE-81. With a writable selection, the compiler rejects the
required `cf-select` items containing the placeholder and mapped options. A
native select with mapped options also failed verification.

```text
main.tsx:11:63 [Type error] invalid attribute items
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

### Sorting

The original text comparator and both components fail independently. The
diagnostic positions below refer to `left.localeCompare(right)`,
`cf-empty-state` and `cf-table`, respectively.

```text
main.tsx:15:55 [Unresolved type] unsupported member localeCompare for String
main.tsx:23:79 [Type error] unregistered component
main.tsx:23:103 [Type error] unregistered component
```

Code point comparison can change text order. Native table markup would drop
assertions that inspect the two component types. The row order must also change
in storage. Assigning a sorted array directly to the collection gave
`main.tsx:17:9 [Type error] Array is not assignable to Collection`.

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

The demo depends on SortableTable, OptionPicker and DiceRoller in addition to
the three passing children. A reduced die for the demo fails at the replayable
event draw, even with a valid side count.

```text
main.tsx:7:21 [PLAN-4] call a resolved helper
s.value=Math.floor(ctx.random()*(faces>0?faces:6))+1;
```

A host with constant dice or omitted children cannot establish the four original
assertions about the two complete host instances.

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

- `deno task check-row-patterns` verified 35 entries and 52 plans, including
  nine product entries and 13 product plans. A temporary launcher forwarded the
  task's Cargo invocation to the prebuilt `commonfabric-compiler` in
  `compiled-row-v2/runtime/core/target/debug`. No Rust build ran.
- The same directory's `cf-row test` passed all 18 cases in five product test
  modules with seed 0, including the unchanged Counter suite.
- Separate temporary native hosts compiled and instantiated all four collection
  bindings. The plain evaluator mounted the actual checklist and ledger in
  parents, clicked Remove in each view and checked the surviving parent row by
  object identity for Buy bread, Cheese and the first Milk. The plain evaluator
  uses a fixture collection. It does not establish native event delivery across
  an application boundary.
- Host boundary, pattern tiers and append-only baselines passed. No browser or
  deployment verification ran.

## Wave 83d addendum

At `83d1c5eea3`, **0 of 9 requested modules rebuilt, 9 blocked**. The ten
original suites below still require all 222 assertion steps. None of the probes
count as a passing counterpart. The Wave 73a counts above describe that wave
alone.

Each row gives the first diagnostic from `cf-row test --json` at seed 0 on a
reduced source with its own test, except that the die used the full
implementation. Locations are relative to those temporary files. The
[apps report](../apps/PART2-REPORT-apps-wave83d.md) identifies the shared
binary. Requirement IDs refer to the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md) and
[test contract](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md).
The IDs identify the affected contract, including features the language
explicitly excludes.

| Blocked module            |   Steps | Requirement and required behavior                                                                         | First diagnostic                                                                                            |
| ------------------------- | ------: | --------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| Dice Roller               |      10 | T-LANG-3, LANG-33. Validate the floored face count and draw from the event.                               | `main.tsx:29:10 [PLAN-35] use a constant scalar capture` at `Number.isFinite(faces)`                        |
| Option Picker             |      11 | LANG-109. Supply the leading None entry and ordered options on a writable `cf-select`.                    | `probe.tsx:5:61 [Type error] invalid attribute items`                                                       |
| Sortable Table            |      27 | LANG-75, T-LANG-3. Preserve the text comparator when sorting stored rows.                                 | `probe.tsx:4:22 [Unresolved type] unsupported member localeCompare for String`                              |
| Source Row Count          |      27 | LANG-108, LIFE-78. Aggregate the labeled `source` with its predicate and schema errors.                   | `probe.tsx:1:1 [Unresolved type] no authoring export SqliteDb`                                              |
| Bills This Month          |      26 | LANG-55, LANG-109. Assertion 5 reads the `message` of `cf-empty-state`.                                   | `probe.tsx:3:22 [Type error] unregistered component`                                                        |
| Ledger Month Transactions |      30 | LANG-108, LIFE-78. Read the bank database's local month, deletion filter and newest 500.                  | `probe.tsx:1:1 [Unresolved type] no authoring export SqliteDb`                                              |
| Mailbox Month Headers     | 32 + 12 | LANG-108, LIFE-78. Query the mail database with sender join and exercise the 600-message ceiling fixture. | `probe.tsx:1:1 [Unresolved type] no authoring export SqliteDb`                                              |
| Collection naming · board |      44 | LANG-100. Keep the externally supplied name map with arbitrary keys and live members.                     | `probe.tsx:3:32 [Unresolved type] unsupported type Record; write a concrete type` at `Record<string, Item>` |
| Collection naming · item  |       3 | LANG-95, LANG-109. Bind both completion targets to the text editor in `render-shape.test.tsx`.            | `probe.tsx:5:53 [Type error] invalid attribute $mentionable`                                                |

The dice test also needs replayable randomness independently of face validation.
A handler with just `s.value = ctx.random()` fails at
`draw.tsx:4:13 [PLAN-4] call a resolved helper`. The same diagnostic occurs at
`draw.tsx:4:24` for `Math.floor(ctx.random() * 6) + 1`. The authoring
declaration alone does not establish that this binary lowers the call.

## Wave 84c

**Bills This Month passes.** The native case in
`primitives/bills-this-month/main.test.tsx` covers all 26 original assertions.
It checks one-to-one matches, shared merchant words, tokenless names and
unmatched payments. It also reads the projected headings, the empty state's
`message` and the ordered amounts rendered with `toFixed(2)`.
