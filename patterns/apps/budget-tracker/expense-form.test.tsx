/** Checks the form verbs and the lifetime of a budget reference. */

import { test, wait } from "@commonfabric/pattern-language/test";

import Holder from "./holder.tsx";
import Tracker from "./main.tsx";

/** A second session updates the selected limit without replacing the row. */
export const identity =
  test("reads and removes a budget held across a limit update", (t) => {
    const a = t.owner("Ada");
    const b = a.session("Other");
    const app = Holder({});
    return [
      a.sends(app.setBudget, { category: "Food", limit: 100 }),
      a.sends(app.hold, undefined),
      a.sees(app.matches, true),
      a.sees(app.limit, 100),
      b.sends(app.setBudget, { category: "Travel", limit: 20 }),
      b.sends(app.setBudget, { category: " Food ", limit: 250 }),
      a.sees(app.limits, [250, 20]),
      a.sees(app.matches, true),
      a.sees(app.limit, 250),
      a.sends(app.remove, undefined),
      a.sees(app.limits, [20]),
    ];
  });

/** Invalid input leaves both lists intact. The UTC day supplies missing dates. */
export const validation =
  test("validates the verbs and defaults missing expense fields", (t) => {
    const a = t.owner("Ada");
    const app = Tracker({});
    return [
      a.sends(app.addExpense, { description: "  ", amount: 5 }),
      a.sends(app.addExpense, { description: "Refund", amount: 0 }),
      a.sends(app.addExpense, { description: "Refund", amount: -3 }),
      a.sends(app.setBudget, { category: "  ", limit: 10 }),
      a.sends(app.setBudget, { category: "Travel", limit: -1 }),
      a.sends(app.removeBudget, { category: "Travel" }),
      a.sees(app.expenses, []),
      a.sees(app.budgets, []),
      wait({ days: 1 }),
      a.sends(app.addExpense, {
        description: " Bus ",
        amount: 2.5,
        category: "",
        date: "",
      }),
      a.sees(app.expenses, [{
        description: "Bus",
        amount: 2.5,
        category: "Other",
        date: "2023-11-15",
      }]),
      a.sends(app.setBudget, { category: "Travel", limit: 20 }),
      a.sees(app.budgets, [{ category: "Travel", limit: 20 }]),
      a.sends(app.removeBudget, { category: "Travel" }),
      a.sees(app.budgets, []),
    ];
  });
