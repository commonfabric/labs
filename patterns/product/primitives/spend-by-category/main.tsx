/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Totals spending by category within a single currency. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

/** A transaction as supplied by the ledger. */
export interface SpendTransaction {
  category_primary: string;
  amount: number;
  iso_currency_code?: string;
}

type Settings = {
  /** Only this writer may refresh the inputs. Omit for a fixed snapshot. */
  source?: Principal;

  includeIncome: Default<boolean, false>;
};

/** Collection references supplied by a containing pattern. */
export type BoundInput = Settings & { rows: SpendTransaction[] };

type Input = Settings & {
  rows: Default<SpendTransaction[], []>;
};

function categoryOf(name: string): string {
  return name || "UNCATEGORIZED";
}

/** Formats amounts that have already been rounded to cents. */
function money(amount: number): string {
  const value = Math.abs(Math.round(amount * 100));
  const pennies = value % 100;
  return `${amount < 0 ? "-" : ""}${Math.floor(value / 100)}.${
    pennies < 10 ? "0" : ""
  }${pennies}`;
}

/** The source supplies values for the collection to turn into rows. */
export type TransactionValue = {
  category_primary: string;
  amount: number;
  iso_currency_code?: string;
};

const replaceRows = handler<{ rows: TransactionValue[] }, BoundInput>(
  (e, s, ctx) => {
    if (s.source !== ctx.issuer) {
      throw new Error("Only the source can replace rows.");
    }
    for (const old of s.rows.slice()) s.rows.remove(old);
    for (const row of e.rows) {
      s.rows.push({
        category_primary: row.category_primary,
        amount: row.amount,
        iso_currency_code: row.iso_currency_code ?? "",
      });
    }
  },
);

const setIncome = handler<{ include: boolean }, BoundInput>((e, s, ctx) => {
  if (s.source !== ctx.issuer) {
    throw new Error("Only the source can change income.");
  }
  s.includeIncome = e.include;
});

/** Excludes income before checking the currency of the included rows. */
export function spendingView(s: PatternState<Input>) {
  const rows = s.rows.filter((t) =>
    s.includeIncome || t.category_primary !== "INCOME"
  );
  const first = rows.at(0);
  const code = first === undefined ? "" : first.iso_currency_code ?? "";
  const mixed = rows.some((t) => (t.iso_currency_code ?? "") !== code);
  const currency = mixed ? "" : code;
  const errorMessage = mixed
    ? "Cannot total multiple currencies. Supply rows in one currency."
    : "";
  // One representative row per category keeps the rendered list keyed.
  const categories = rows.filter((r) =>
    !mixed &&
    rows.find((x) =>
        categoryOf(x.category_primary) === categoryOf(r.category_primary)
      ) === r
  ).map((r) => {
    const category = categoryOf(r.category_primary);
    const matches = rows.filter((x) =>
      categoryOf(x.category_primary) === category
    );
    const total = Math.round(
      matches.reduce((sum, x) => sum + x.amount, 0) * 100,
    ) / 100;
    return { category, total, count: matches.length };
  }).toSorted((a, b) =>
    b.total - a.total || (a.category < b.category ? -1 : 1)
  );
  const grandTotal = Math.round(
    categories.reduce((sum, c) => sum + c.total, 0) * 100,
  ) / 100;
  const categoryCount = categories.length;
  return {
    replaceRows: replaceRows(s),
    setIncome: setIncome(s),
    name: `Spending by category (${categoryCount})`,
    categories,
    grandTotal,
    categoryCount,
    currency,
    errorMessage,
    [UI]: (
      <section style="display:grid;gap:0.75rem;padding:0.75rem;font-variant-numeric:tabular-nums">
        <h3>Spending by category</h3>
        <span>{money(grandTotal)} {currency}</span>
        <div role="list" style="display:grid;gap:0.5rem">
          {categories.map((c) => (
            <div
              role="listitem"
              style="display:flex;align-items:baseline;gap:0.75rem;flex-wrap:wrap"
            >
              {`${c.category} ${c.count} ${money(c.total)} ${currency}`}
            </div>
          ))}
        </div>
        {mixed && <p role="alert">{errorMessage}</p>}
        {!mixed && categoryCount === 0 && <p>No spending to total.</p>}
      </section>
    ),
  };
}

/** Creates a standalone report with empty defaults. */
export const SpendByCategory = pattern(spendingView);

export default SpendByCategory;
