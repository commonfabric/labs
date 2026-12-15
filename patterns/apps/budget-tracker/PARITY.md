# Budget Tracker test map

Run `bin/cf test patterns/apps/budget-tracker/`. The tracker exports its summary
alongside the two lists. Each category is a value in an ordered
`{ category, spent }` entry. The totals are derived from expenses and budgets.
Missing limits, balances and percentages use `undefined` (LANG-96). A zero limit
has a balance and no percentage.

| Test in the porting reference | Native counterparts                                 | Behavior                                                                                                                                                   |
| ----------------------------- | --------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `main.test.tsx`               | `main.test.tsx` · `summary`, `categories`, `seeded` | Empty lists, currency display, ordered totals, sorted status, colors, changing and dropping a limit, default categories and 1,025 code points of free text |
| `expense-form.test.tsx`       | `expense-form.test.tsx` · `identity`, `validation`  | An independent holder reads and removes the same budget after an update. The verbs validate inputs and supply the UTC day and default category.            |
| `expense-form.test.tsx`       | `main.test.tsx` · `forms`, `access`                 | Rendered fields expose the session drafts directly. The tests exercise invalid input, clearing, updates, both removal buttons and reader restrictions.     |
| `confidential.test.tsx`       | `confidential.test.tsx` · `notes`                   | Two authors, a second session and a reader see the shared amounts and limits. Only the author sees each description.                                       |

The forms parse the whole numeric input with `Number` and require a finite
value. A numeric prefix followed by other text is invalid. The native compiler
rejects `Number.parseFloat` on a draft with `use a constant scalar capture`
(LANG-70, T-LANG-3).

## Confidential notes

`confidential.tsx` stores the amount, category and date in each shared expense.
The description lives in a user-scoped note with a reference to the expense and
a `User(CurrentPrincipal)` confidentiality clause. The scope selects the
author's partition and the clause labels the field (DATA-67). The notes stay out
of grouping, sorting, totals and debug output. Create a confidential expense
through the form or `addExpense` so both rows are created together.

Exact equivalence remains open. LANG-23 requires structured policies. The native
test runner cannot resolve a user atom bound to a principal input (LIFE-80).
Only the author can remove a confidential expense and its note together.
Removing the expense from another partition leaves a reference that can cause a
refused read in the author's partition (DATA-15).
