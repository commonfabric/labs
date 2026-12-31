/** Verifies live totals, displayed order and access to source updates. */

import { control, test } from "@commonfabric/pattern-language/test";

import BoundSpendByCategory from "./bound.tsx";
import Spending from "./main.tsx";

/** Income changes the totals and replacing rows reorders the list. */
export const included = test("groups spending", (t) => {
  const a = t.owner("Ada");
  const app = BoundSpendByCategory({
    source: a,
    rows: [{ category_primary: "FOOD", amount: 20, iso_currency_code: "USD" }, {
      category_primary: "TRAVEL",
      amount: 10,
      iso_currency_code: "USD",
    }, { category_primary: "INCOME", amount: 100, iso_currency_code: "USD" }],
  });
  return [
    a.sees(app.name, "Spending by category (2)"),
    // An empty fill on the list requires its exact rendered text.
    a.fills(control("list", "FOOD 1 20.00 USDTRAVEL 1 10.00 USD"), ""),
    a.sees(app.grandTotal, 30),
    a.sees(app.categoryCount, 2),
    a.sees(app.currency, "USD"),
    a.sees(app.categories, [{ category: "FOOD", total: 20, count: 1 }, {
      category: "TRAVEL",
      total: 10,
      count: 1,
    }]),
    a.sends(app.setIncome, { include: true }),
    a.sees(app.grandTotal, 130),
    a.sees(app.categoryCount, 3),
    a.sends(app.replaceRows, {
      rows: [
        { category_primary: "FOOD", amount: 5, iso_currency_code: "USD" },
        { category_primary: "TRAVEL", amount: 40, iso_currency_code: "USD" },
      ],
    }),
    a.sees(app.grandTotal, 45),
    a.sees(app.categories, [{ category: "TRAVEL", total: 40, count: 1 }, {
      category: "FOOD",
      total: 5,
      count: 1,
    }]),
    a.fills(control("list", "TRAVEL 1 40.00 USDFOOD 1 5.00 USD"), ""),
  ];
});

/** Currency validation applies after the income filter. */
export const currencies =
  test("rejects mixed spending and ignores excluded income", (t) => {
    const a = t.owner("Ada");
    const mixed = Spending({
      rows: [
        { category_primary: "FOOD", amount: 10, iso_currency_code: "USD" },
        { category_primary: "FOOD", amount: 20, iso_currency_code: "EUR" },
      ],
    });
    const excludedIncome = Spending({
      rows: [
        { category_primary: "FOOD", amount: 10, iso_currency_code: "USD" },
        { category_primary: "INCOME", amount: 20, iso_currency_code: "EUR" },
      ],
    });
    return [
      a.sees(mixed.categories, []),
      a.sees(mixed.grandTotal, 0),
      a.sees(mixed.currency, ""),
      a.sees(
        mixed.errorMessage,
        "Cannot total multiple currencies. Supply rows in one currency.",
      ),
      a.fills(
        control(
          "alert",
          "Cannot total multiple currencies. Supply rows in one currency.",
          mixed,
        ),
        "",
      ),
      a.sees(excludedIncome.grandTotal, 10),
      a.sees(excludedIncome.currency, "USD"),
      a.sees(excludedIncome.errorMessage, ""),
    ];
  });

/** Equal totals sort by name after grouping and rounding. */
export const groups =
  test("totals repeated categories and protects the source", (t) => {
    const a = t.owner("Ada");
    const w = t.writer("Ben");
    const r = t.reader("Cam");
    const app = Spending({
      source: a,
      rows: [{ category_primary: "", amount: 2 }, {
        category_primary: "OTHER",
        amount: 3,
      }, { category_primary: "UNCATEGORIZED", amount: 1.001 }],
    });
    const fixed = Spending({});
    return [
      a.sends(fixed.replaceRows, { rows: [] }).refused("handler"),
      a.sends(fixed.setIncome, { include: true }).refused("handler"),
      w.sends(app.replaceRows, { rows: [] }).refused("handler"),
      w.sends(app.setIncome, { include: true }).refused("handler"),
      r.sends(app.replaceRows, { rows: [] }).refused("handler"),
      r.sends(app.setIncome, { include: true }).refused("handler"),
      r.sees(app.categories, [{ category: "OTHER", count: 1, total: 3 }, {
        category: "UNCATEGORIZED",
        count: 2,
        total: 3,
      }]),
      r.sees(app.grandTotal, 6),
    ];
  });
