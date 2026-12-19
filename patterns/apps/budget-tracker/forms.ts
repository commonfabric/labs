/** Shares the form drafts and the budget operations between both ledgers. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

/** One limit per category, updated in place for holders of the row. */
export interface Budget {
  category: string;
  limit: number;
}

/** Shared limits and session-local drafts for both forms. */
export type Forms = {
  budgets: Default<Budget[], []>;
  description: PerSession<Default<string, "">>;
  amount: PerSession<Default<string, "">>;
  category: PerSession<Default<string, "Other">>;
  budgetCategory: PerSession<Default<string, "">>;
  limit: PerSession<Default<string, "">>;
};

/** Event for an expense with optional category and date. */
export type Addition = {
  description: string;
  amount: number;
  category?: string;
  date?: string;
};

/** Formats the runtime day as a UTC date. */
export function today(utcDay: number): string {
  return new Date(utcDay * 86400000).toISOString().slice(0, 10);
}

/** Requires a description and a positive finite amount. */
export function validExpense(description: string, amount: number): boolean {
  return description.trim() !== "" && Number.isFinite(amount) && amount > 0;
}

/** Sets a nonnegative limit, preserving the original row and its order. */
export const setBudget = handler<{ category: string; limit: number }, Forms>(
  (e, s) => {
    const category = e.category.trim();
    if (category === "" || !Number.isFinite(e.limit) || e.limit < 0) return;
    const existing = s.budgets.find((b) => b.category === category);
    if (existing === undefined) s.budgets.push({ category, limit: e.limit });
    else existing.limit = e.limit;
  },
);

/** Commits a valid limit and clears its drafts. */
export const submitBudget = handler<void, Forms>((_, s) => {
  const category = s.budgetCategory.trim();
  const limit = Number(s.limit);
  if (
    category === "" || s.limit.trim() === "" || !Number.isFinite(limit) ||
    limit < 0
  ) return;
  const existing = s.budgets.find((b) => b.category === category);
  if (existing === undefined) s.budgets.push({ category, limit });
  else existing.limit = limit;
  s.budgetCategory = "";
  s.limit = "";
});

/** Removes the limit for one exact category. */
export const removeBudget = handler<{ category: string }, Forms>(
  ({ category }, s) => {
    const row = s.budgets.find((b) => b.category === category);
    if (row !== undefined) s.budgets.remove(row);
  },
);

/** Removes the selected row by identity. */
export const removeBudgetRow = handler<{ budget: Budget }, Forms>(
  ({ budget }, s) => {
    if (s.budgets.includes(budget)) s.budgets.remove(budget);
  },
);

/** Draft expense description. */
export const editDescription = handler<{ value: string }, Forms>((e, s) => {
  s.description = e.value;
});

/** Draft expense amount. */
export const editAmount = handler<{ value: string }, Forms>((e, s) => {
  s.amount = e.value;
});

/** Draft expense category. */
export const editCategory = handler<{ value: string }, Forms>((e, s) => {
  s.category = e.value;
});

/** Draft category for a limit. */
export const editBudgetCategory = handler<{ value: string }, Forms>((e, s) => {
  s.budgetCategory = e.value;
});

/** Draft limit in currency units. */
export const editLimit = handler<{ value: string }, Forms>((e, s) => {
  s.limit = e.value;
});

/** Applies the last matching limit, leaving a missing percentage empty. */
export function status(
  category: string,
  spentByCategory: { category: string; spent: number }[],
  budgets: Budget[],
) {
  const entry = spentByCategory.find((entry) => entry.category === category);
  const spent = entry === undefined ? 0 : entry.spent;
  const limits = budgets.filter((b) => b.category === category).slice(-1);
  const limit = limits.map((b) => b.limit).at(0);
  const remaining = limits.map((b) => b.limit - spent).at(0);
  const percentUsed = limits.filter((b) => b.limit > 0).map((b) =>
    spent / b.limit * 100
  ).at(0);
  return { category, spent, limit, remaining, percentUsed };
}

/** Formats the available limit and percent with the amount they describe. */
export function statusText(
  category: string,
  spent: number,
  limit: number | undefined,
  percent: number | undefined,
): string {
  const cap = limit === undefined ? "" : ` / $${limit ?? 0}`;
  const used = percent === undefined ? "" : ` (${(percent ?? 0).toFixed(0)}%)`;
  return `${category}: $${spent.toFixed(2)}${cap}${used}`;
}
