/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Compares grouped spending with exact, normalized and aliased budgets. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

/** A named budget in whole currency units. */
export interface BudgetRow {
  category: string;
  budget: number;
}

/** A bank category and its spending in whole currency units. */
export interface SpendRow {
  category: string;
  total: number;
}

type Settings = {
  useAliases: Default<boolean, true>;

  /** Only this writer may refresh the inputs. Omit for a fixed snapshot. */
  source?: Principal;
};

/** Collection references supplied by a containing pattern. */
export type BoundInput = Settings & { budgets: BudgetRow[]; spend: SpendRow[] };

type Input = Settings & {
  budgets: Default<BudgetRow[], []>;
  spend: Default<SpendRow[], []>;
};

function normalize(name: string): string {
  return name.toLowerCase().replace(/[\s_-]+/g, "");
}

/** Maps a normalized personal budget name to a normalized bank category. */
function alias(key: string): string {
  if (key === "groceries" || key === "dining" || key === "restaurants") {
    return "foodanddrink";
  }
  if (key === "utilities" || key === "rent") return "rentandutilities";
  if (key === "transport" || key === "transportation") return "transportation";
  if (key === "health" || key === "medical") return "medical";
  if (key === "entertainment") return "entertainment";
  return "";
}

function cents(amount: number): number {
  return Math.round(amount * 100) / 100;
}

/** Formats amounts that have already been rounded to cents. */
function money(amount: number): string {
  const value = Math.abs(Math.round(amount * 100));
  const pennies = value % 100;
  return `${amount < 0 ? "-" : ""}${Math.floor(value / 100)}.${
    pennies < 10 ? "0" : ""
  }${pennies}`;
}

const replaceSpend = handler<
  { spend: { category: string; total: number }[] },
  BoundInput
>((e, s, ctx) => {
  if (ctx.issuer !== s.source) {
    throw new Error("Only the source can replace spending.");
  }
  for (const old of s.spend.slice()) s.spend.remove(old);
  for (const row of e.spend) {
    s.spend.push({ category: row.category, total: row.total });
  }
});

/** Matches each budget once, keeping the first spelling in the statement. */
export function comparisonView(s: PatternState<Input>) {
  const spend = s.spend.filter((r) => r.category !== "");
  const budgets = s.budgets.filter((b) => b.category !== "").map((b) => {
    const key = normalize(b.category);
    const exact = spend.some((x) => x.category === b.category);
    const direct = spend.some((x) => normalize(x.category) === key);
    const fallback = alias(key);
    const categoryKey = direct ? key : fallback;
    const matched = direct ||
      (s.useAliases && fallback !== "" &&
        spend.some((x) => normalize(x.category) === fallback));
    const via: string = exact ? "exact" : direct ? "normalized" : "alias";
    return {
      original: b,
      name: b.category,
      budget: b.budget,
      categoryKey,
      matched,
      via,
    };
  });
  const matched = budgets.filter((b) => b.matched);
  // The first budget in each group determines the order of tied deltas.
  const rows = matched.filter((b) =>
    matched.find((x) => x.categoryKey === b.categoryKey)?.original ===
      b.original
  ).map((b) => {
    const group = matched.filter((x) => x.categoryKey === b.categoryKey);
    const spending = spend.filter((x) =>
      normalize(x.category) === b.categoryKey
    );
    const first = spending.at(0);
    const category = first === undefined ? "" : first.category;
    const budget = group.reduce((sum, x) => sum + x.budget, 0);
    const actual = cents(spending.reduce((sum, x) => sum + x.total, 0));
    const budgetNames = group.map((x) => x.name).join(" + ");
    const matchedVia: string = group.some((x) => x.via === "alias")
      ? "alias"
      : group.some((x) => x.via === "normalized")
      ? "normalized"
      : "exact";
    return {
      category,
      budgetNames,
      budget: cents(budget),
      actual,
      delta: cents(budget - actual),
      matchedVia,
    };
  }).toSorted((a, b) => a.delta - b.delta);
  const unmatchedBudgets = budgets.filter((b) => !b.matched).map((b) => b.name);
  const unmatchedSpend = spend.filter((x) =>
    spend.find((r) => normalize(r.category) === normalize(x.category)) === x &&
    !matched.some((b) => b.categoryKey === normalize(x.category))
  ).map((x) => x.category);
  const overCount = rows.filter((r) => r.delta < 0).length;
  const totalBudget = cents(rows.reduce((sum, r) => sum + r.budget, 0));
  const totalActual = cents(rows.reduce((sum, r) => sum + r.actual, 0));
  return {
    rows,
    unmatchedBudgets,
    unmatchedSpend,
    overCount,
    totalActual,
    totalBudget,
    name: `Budget vs actual (${overCount} over)`,
    replaceSpend: replaceSpend(s),
    [UI]: (
      <section style="display:grid;gap:0.75rem;padding:0.75rem;font-variant-numeric:tabular-nums">
        <h3>Budget vs actual</h3>
        <p>{money(totalActual)} / {money(totalBudget)}</p>
        <div role="list" style="display:grid;gap:0.5rem">
          {rows.map((row) => (
            <div
              role="listitem"
              style="display:flex;align-items:baseline;gap:0.75rem;flex-wrap:wrap"
            >
              <strong>{row.category}</strong>
              <span role="note" style="flex:1">
                {row.matchedVia === "alias"
                  ? `${row.budgetNames} (alias)`
                  : row.budgetNames}
              </span>
              <span>{`${money(row.actual)} / ${money(row.budget)}`}</span>
              <span>
                {row.delta < 0
                  ? `over ${money(-row.delta)}`
                  : `left ${money(row.delta)}`}
              </span>
            </div>
          ))}
        </div>
        {rows.length === 0 && <p>No budget matched any spending.</p>}
        {(unmatchedBudgets.length > 0 || unmatchedSpend.length > 0) && (
          <p role="status">
            {`Unmatched budgets: ${
              unmatchedBudgets.join(", ") || "none"
            }. Unmatched spending: ${unmatchedSpend.join(", ") || "none"}.`}
          </p>
        )}
      </section>
    ),
  };
}

/** Creates a standalone report with empty defaults. */
export const BudgetVsActual = pattern(comparisonView);

export default BudgetVsActual;
