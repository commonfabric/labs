---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record of the deliberate contract break taken when the budget tracker's per-category totals became a list of entries in place of a record keyed by category."
---

# Budget tracker: per-category totals become entries

`apps/budget-tracker/data-view.tsx` returned `spentByCategory` as a record
whose keys were the expense categories and whose values were the totals. A
category is free text that nothing bounds, and FVJ1 holds a record key to 1,024
code points (#10475). An expense whose category was longer made the derived
record impossible to store: measured on `main` at `5535b9ad4f` with a 1,025
code-point category, the commit of the derived result was refused with
`Cannot encode a record key of 1025 code points, past the limit of 1024`, and
the refusal repeated 544 times in the first minute without the test run ending.

`spentByCategory` is now a list of `{ category, spent }` entries, one per
category in the order its first expense appears, so a category is only ever a
value. `budgetStatus` was already a list of that kind and keeps its shape. No
other pattern reads `spentByCategory`: the tracker's two entries, `main.tsx`
and `confidential.tsx`, return only their own `expenses` and `budgets`.

## What the proof reports

`apps/budget-tracker/data-view.tsx` over the one baseline recorded before this
change, `20260729T020824Z-vZ6FzGnFLVYnNW-2`, blames the single path
`result.spentByCategory`: the recorded contract declared a record of numbers
there, and a list is not one. No other pattern's contract moved. The new
contract is recorded as the data view's second baseline,
`20261210T213333Z-vaDOEmn05NFF4YK6`.

## What happens to a piece holding the old shape

The value is derived from the piece's expenses, so an update recomputes it. A
vintage captured by running `main.test.tsx` on `main` at `5535b9ad4f` and
replayed under the new source applied cleanly, and the gate reported the
recomputed value as the only change:

```text
updating /patterns/apps/budget-tracker/data-view.tsx (default) APPLIED CLEANLY
but stranded state the vintage held: spentByCategory (was
{"Food":40,"Other":2.5}, now
[{"category":"Food","spent":40},{"category":"Other","spent":2.5}])
```

A piece holding an over-long category never stored its record, so it holds
the last record it could store, and the update stores the entries in its
place. `cf piece setsrc` reads neither this record nor the accepted-break
registry, so updating a piece by hand is refused and needs
`--dangerously-allow-incompatible-schema`; the automatic updater performs no
structural check and applies it.

## Where the decision is declared

`tasks/pattern-compat-accepted-breaks.ts`, as one entry bounded to the
baseline above and to `result.spentByCategory`.
