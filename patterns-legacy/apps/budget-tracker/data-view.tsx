/**
 * Budget Tracker - Data View Sub-Pattern
 *
 * Displays computed summaries: totals, by-category breakdown, budget status.
 * Read-only view - uses Reactive<> since it only reads data.
 */
import { computed, NAME, pattern, Reactive, UI } from "commonfabric";
import { type CategoryBudget, type Expense } from "./schemas.tsx";

// Sub-patterns use Reactive for read-only access (no Writable<> needed)
interface Input {
  expenses: Reactive<Expense[]>;
  budgets: Reactive<CategoryBudget[]>;
}

export default pattern<Input>(({ expenses, budgets }) => {
  // Computed values
  const totalSpent = computed(() => {
    if (!Array.isArray(expenses)) return 0;
    return expenses.reduce((sum, e) => sum + (e.amount || 0), 0);
  });

  // One entry per category, in the order its first expense appears. A category
  // is free text, and storage holds a record key to 1,024 code points, so a
  // category is a value in its entry and never a key.
  const spentByCategory = computed(() => {
    if (!Array.isArray(expenses)) return [];
    const totals = new Map<string, number>();
    for (const expense of expenses) {
      const cat = expense.category || "Other";
      totals.set(cat, (totals.get(cat) || 0) + (expense.amount || 0));
    }
    return Array.from(totals, ([category, spent]) => ({ category, spent }));
  });

  const budgetStatus = computed(() => {
    if (!Array.isArray(spentByCategory)) return [];
    const spent = new Map<string, number>(
      spentByCategory.map((entry) => [entry.category, entry.spent]),
    );

    const allCategories = new Set<string>(spent.keys());
    if (Array.isArray(budgets)) {
      for (const b of budgets) {
        allCategories.add(b.category);
      }
    }

    const budgetMap = new Map<string, number>();
    if (Array.isArray(budgets)) {
      for (const b of budgets) {
        budgetMap.set(b.category, b.limit);
      }
    }

    return Array.from(allCategories)
      .sort()
      .map((category) => {
        const categorySpent = spent.get(category) || 0;
        const limit = budgetMap.get(category) ?? null;
        const remaining = limit !== null ? limit - categorySpent : null;
        const percentUsed = limit !== null && limit > 0
          ? (categorySpent / limit) * 100
          : null;

        return {
          category,
          spent: categorySpent,
          limit,
          remaining,
          percentUsed,
        };
      });
  });

  return {
    [NAME]: "Budget Data View",
    [UI]: (
      <div style={{ fontFamily: "system-ui", padding: "1rem" }}>
        <h3 style={{ margin: "0 0 1rem 0" }}>Summary</h3>

        <div style={{ marginBottom: "1rem" }}>
          <strong>Total Spent:</strong> ${computed(() => totalSpent.toFixed(2))}
        </div>

        <h4 style={{ margin: "0 0 0.5rem 0" }}>By Category</h4>
        <div style={{ marginBottom: "1rem" }}>
          {computed(() =>
            spentByCategory.map((entry) => (
              <div>
                {entry.category}: ${entry.spent.toFixed(2)}
              </div>
            ))
          )}
        </div>

        <h4 style={{ margin: "0 0 0.5rem 0" }}>Budget Status</h4>
        <div>
          {computed(() =>
            budgetStatus.map((status) => (
              <div
                style={{
                  padding: "0.5rem",
                  marginBottom: "0.25rem",
                  background:
                    status.percentUsed !== null && status.percentUsed > 100
                      ? "#fee"
                      : "#efe",
                  borderRadius: "4px",
                }}
              >
                <strong>{status.category}</strong>: ${status.spent.toFixed(2)}
                {status.limit !== null && (
                  <span>
                    / ${status.limit} ({status.percentUsed?.toFixed(0)}%)
                  </span>
                )}
              </div>
            ))
          )}
        </div>
      </div>
    ),
    totalSpent,
    spentByCategory,
    budgetStatus,
  };
});
