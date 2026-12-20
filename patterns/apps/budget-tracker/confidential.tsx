// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Keeps each description in a labeled note in its author’s partition. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

import {
  type Addition,
  editAmount,
  editBudgetCategory,
  editCategory,
  editDescription,
  editLimit,
  type Forms,
  removeBudget,
  removeBudgetRow,
  setBudget,
  status,
  statusText,
  submitBudget,
  today,
  validExpense,
} from "./forms.ts";

interface Expense {
  amount: number;
  category: string;
  date: string;
}

interface Note {
  expense: Expense;
  description: Confidential<
    string,
    readonly [{
      type: "https://commonfabric.org/cfc/atom/User";
      subject: CurrentPrincipal;
    }]
  >;
}

type Input = Forms & {
  expenses: Default<Expense[], []>;
  notes: PerUser<Default<Note[], []>>;
};

const addExpense = handler<Addition, Input>((e, s, { utcDay }) => {
  if (!validExpense(e.description, e.amount)) return;
  s.expenses.push({
    amount: e.amount,
    category: e.category || "Other",
    date: e.date || today(utcDay),
  });
  const expense = s.expenses.at(-1);
  if (expense === undefined) throw new Error("Missing new expense");
  s.notes.push({ expense, description: e.description.trim() });
});

const submitExpense = handler<void, Input>((_, s, { utcDay }) => {
  const amount = Number(s.amount);
  if (!validExpense(s.description, amount)) return;
  s.expenses.push({
    amount,
    category: s.category.trim() || "Other",
    date: today(utcDay),
  });
  const expense = s.expenses.at(-1);
  if (expense === undefined) throw new Error("Missing new expense");
  s.notes.push({ expense, description: s.description.trim() });
  s.description = "";
  s.amount = "";
  s.category = "Other";
});

const removeExpense = handler<{ expense: Expense }, Input>(({ expense }, s) => {
  if (!s.expenses.includes(expense)) return;
  const note = s.notes.find((n) => n.expense === expense);
  // Only the author can retire the note with its expense. Removing the
  // shared row alone leaves a dangling reference in the author's partition.
  if (note === undefined) {
    throw new Error("Only the author can remove this expense.");
  }
  s.notes.remove(note);
  s.expenses.remove(expense);
});

/** Uses the first expense in each group to order categories. */
function tracker(s: PatternState<Input>) {
  const editable = myRole() === "owner" || myRole() === "writer";
  const discard = removeExpense(s);
  const clear = removeBudgetRow(s);
  const totalSpent = s.expenses.reduce((sum, e) => sum + e.amount, 0);
  // Free text stays in values. The first expense supplies the row identity.
  const spentByCategory = s.expenses.filter((e) =>
    s.expenses.find((x) =>
      (x.category || "Other") === (e.category || "Other")
    ) === e
  ).map((e) => {
    const category = e.category || "Other";
    const spent = s.expenses.filter((x) => (x.category || "Other") === category)
      .reduce((sum, x) => sum + x.amount, 0);
    return { category, spent };
  });
  const categories = spentByCategory.map((entry) => entry.category).concat(
    s.budgets.filter((b) =>
      !spentByCategory.some((entry) => entry.category === b.category) &&
      s.budgets.find((x) => x.category === b.category) === b
    ).map((b) => b.category),
  );
  const budgetStatus = categories.toSorted((a, b) => a < b ? -1 : a > b ? 1 : 0)
    .map((category) => status(category, spentByCategory, s.budgets));
  return {
    name: "Budget Tracker (confidential notes)",
    expenses: s.expenses.map((e) => ({
      description: s.notes.find((n) => n.expense === e)?.description ?? "",
      amount: e.amount,
      category: e.category,
      date: e.date,
    })),
    budgets: s.budgets.map((b) => ({ category: b.category, limit: b.limit })),
    totalSpent,
    spentByCategory,
    budgetStatus,
    addExpense: addExpense(s),
    expenseRows: s.expenses,
    removeExpense: discard,
    setBudget: setBudget(s),
    removeBudget: removeBudget(s),
    [UI]: (
      <section style="display:flex;flex-wrap:wrap;gap:2rem;padding:1rem;font-family:system-ui;font-variant-numeric:tabular-nums">
        <div style="flex:1 1 18rem">
          {editable && (
            <div style="display:grid;gap:0.5rem">
              <h3>Add Expense</h3>
              <cf-input
                aria-label="Description"
                placeholder="Private description"
                value={s.description}
                oncf-input={editDescription(s)}
              />
              <cf-input
                aria-label="Amount"
                placeholder="Amount"
                value={s.amount}
                oncf-input={editAmount(s)}
              />
              <cf-input
                aria-label="Category"
                placeholder="Category"
                value={s.category}
                oncf-input={editCategory(s)}
              />
              <button type="button" onClick={submitExpense(s)}>
                Add Expense
              </button>
            </div>
          )}
          <h4>Expenses ({s.expenses.length})</h4>
          {s.expenses.map((e) => (
            <div style="display:flex;gap:0.5rem;padding:0.5rem;border-bottom:1px solid #eee">
              <span style="flex:1">
                {s.notes.find((n) => n.expense === e)?.description ??
                  "Private note"} - ${e.amount} ({e.category})
              </span>
              {editable && s.notes.some((n) => n.expense === e) && (
                <button
                  type="button"
                  aria-label={`Remove expense ${s.expenses.indexOf(e) + 1}`}
                  onClick={() => discard({ expense: e })}
                >
                  ×
                </button>
              )}
            </div>
          ))}
          {editable && (
            <div style="display:grid;gap:0.5rem">
              <h3>Set Budget Limit</h3>
              <cf-input
                aria-label="Budget category"
                placeholder="Category (e.g. Food)"
                value={s.budgetCategory}
                oncf-input={editBudgetCategory(s)}
              />
              <cf-input
                aria-label="Monthly limit"
                placeholder="Monthly limit"
                value={s.limit}
                oncf-input={editLimit(s)}
              />
              <button type="button" onClick={submitBudget(s)}>
                Set Budget
              </button>
            </div>
          )}
          <h4>Budgets ({s.budgets.length})</h4>
          {s.budgets.map((b) => (
            <div style="display:flex;gap:0.5rem;padding:0.5rem">
              <span style="flex:1">{b.category}: ${b.limit}</span>
              {editable && (
                <button
                  type="button"
                  aria-label={`Remove budget ${b.category}`}
                  onClick={() => clear({ budget: b })}
                >
                  ×
                </button>
              )}
            </div>
          ))}
        </div>
        <div style="flex:1 1 18rem;overflow-wrap:anywhere">
          <h3>Summary</h3>
          <strong role="status" aria-label="Total Spent">
            Total Spent: ${totalSpent.toFixed(2)}
          </strong>
          <h4>By Category</h4>
          {spentByCategory.map((entry) => (
            <div role="note" aria-label={entry.category}>
              {entry.category}: ${entry.spent.toFixed(2)}
            </div>
          ))}
          <h4>Budget Status</h4>
          {budgetStatus.map((item) => (
            <div
              role="status"
              aria-label={item.category}
              style={{
                padding: "0.5rem",
                marginBottom: "0.25rem",
                borderRadius: "4px",
                backgroundColor: (item.percentUsed ?? 0) > 100
                  ? "#fee"
                  : "#efe",
              }}
            >
              {statusText(
                item.category,
                item.spent,
                item.limit,
                item.percentUsed,
              )}
            </div>
          ))}
        </div>
      </section>
    ),
  };
}

/** Shared ledger with a read-only summary for readers. */
export default pattern(tracker);
