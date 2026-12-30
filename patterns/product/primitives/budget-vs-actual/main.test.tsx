/** Verifies live totals, displayed order and access to source updates. */

import { control, test } from "@commonfabric/pattern-language/test";

import BoundBudgetVsActual from "./bound.tsx";
import Budget from "./main.tsx";

/** The largest overspend comes first after each statement. */
export const aliases = test("matches budgets by alias", (t) => {
  const a = t.owner("Ada");
  const app = BoundBudgetVsActual({
    source: a,
    budgets: [{ category: "groceries", budget: 100 }, {
      category: "transport",
      budget: 50,
    }],
    spend: [{ category: "FOOD_AND_DRINK", total: 80 }, {
      category: "food-and-drink",
      total: 30,
    }, { category: "TRANSPORTATION", total: 20 }],
  });
  return [
    a.sees(app.name, "Budget vs actual (1 over)"),
    a.sees(app.rows, [{ actual: 110, matchedVia: "alias" }, { actual: 20 }]),
    a.sees(app.totalActual, 130),
    a.sees(app.unmatchedSpend, []),
    a.sees(app.overCount, 1),
    // An empty fill on the list requires its exact rendered text.
    a.fills(
      control(
        "list",
        "FOOD_AND_DRINKgroceries (alias)110.00 / 100.00over 10.00TRANSPORTATIONtransport (alias)20.00 / 50.00left 30.00",
      ),
      "",
    ),
    a.sends(app.replaceSpend, {
      spend: [{ category: "FOOD_AND_DRINK", total: 10 }, {
        category: "TRANSPORTATION",
        total: 100,
      }],
    }),
    a.sees(app.rows, [{ category: "TRANSPORTATION" }, {
      category: "FOOD_AND_DRINK",
    }]),
    a.fills(
      control(
        "list",
        "TRANSPORTATIONtransport (alias)100.00 / 50.00over 50.00FOOD_AND_DRINKgroceries (alias)10.00 / 100.00left 90.00",
      ),
      "",
    ),
  ];
});

/** Prototype names remain unmatched and the explanation preserves input order. */
export const unmatched = test("reports both unmatched lists", (t) => {
  const a = t.owner("Ada");
  const names = Budget({
    budgets: [{ category: "constructor", budget: 10 }, {
      category: "__proto__",
      budget: 20,
    }],
    spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
  });
  return [
    a.sees(names.unmatchedBudgets, ["constructor", "__proto__"]),
    a.sees(names.unmatchedSpend, ["FOOD_AND_DRINK"]),
    a.sees(names.rows, []),
    a.fills(
      control(
        "status",
        "Unmatched budgets: constructor, __proto__. Unmatched spending: FOOD_AND_DRINK.",
      ),
      "",
    ),
  ];
});

/** A group reports its least direct match and counts spending once. */
export const kinds =
  test("combines exact, normalized and alias budgets", (t) => {
    const a = t.owner("Ada");
    const exact = Budget({
      budgets: [{ category: "FOOD_AND_DRINK", budget: 100 }],
      spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
    });
    const normalized = Budget({
      budgets: [{ category: "foodanddrink", budget: 100 }],
      spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
    });
    const mixedNames = Budget({
      budgets: [{ category: "FOOD_AND_DRINK", budget: 100 }, {
        category: "groceries",
        budget: 20,
      }],
      spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
    });
    const mixedSpellings = Budget({
      budgets: [{ category: "FOOD_AND_DRINK", budget: 100 }, {
        category: "foodanddrink",
        budget: 20,
      }],
      spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
    });
    return [
      a.sees(exact.rows, [{ matchedVia: "exact" }]),
      a.sees(normalized.rows, [{ matchedVia: "normalized" }]),
      a.sees(mixedNames.rows, [{ matchedVia: "alias", actual: 30 }]),
      a.sees(mixedNames.totalBudget, 120),
      a.sees(mixedSpellings.rows, [{ matchedVia: "normalized", budget: 120 }]),
      a.fills(
        control("note", "FOOD_AND_DRINK + groceries (alias)", mixedNames),
        "",
      ),
    ];
  });

/** Only the designated writer can supply a new statement. */
export const access =
  test("keeps input read-only by default and respects the alias switch", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Cam");
    const app = Budget({
      source: a,
      useAliases: false,
      budgets: [{ category: "groceries", budget: 100 }],
      spend: [{ category: "FOOD_AND_DRINK", total: 30 }],
    });
    const fixed = Budget({});
    return [
      a.sends(fixed.replaceSpend, { spend: [] }).refused("handler"),
      b.sends(app.replaceSpend, { spend: [] }).refused("handler"),
      r.sends(app.replaceSpend, { spend: [] }).refused("handler"),
      r.sees(app.rows, []),
      r.sees(app.unmatchedBudgets, ["groceries"]),
      r.sees(app.unmatchedSpend, ["FOOD_AND_DRINK"]),
    ];
  });
