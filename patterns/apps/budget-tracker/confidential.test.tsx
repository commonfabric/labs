/** Checks that only the note's author can read it alongside the shared amount. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import Tracker from "./confidential.tsx";

/** Descriptions follow a principal across sessions and stay out of totals. */
export const notes =
  test("shares amounts and limits but isolates descriptions by author", (t) => {
    const a = t.owner("Ada");
    const other = a.session("Other");
    const b = t.writer("Ben");
    const c = t.reader("Cam");
    const app = Tracker({});
    return [
      a.sends(app.addExpense, {
        description: "pharmacy",
        amount: 42.5,
        category: "Health",
        date: "2026-08-01",
      }),
      b.fills(field("Description"), "interview"),
      b.fills(field("Amount"), "6.5"),
      b.fills(field("Category"), "Dining"),
      b.presses(button("Add Expense")),
      a.sends(app.setBudget, { category: "Health", limit: 100 }),
      a.sees(app.expenses, [{ description: "pharmacy", amount: 42.5 }, {
        description: "",
      }]),
      other.sees(app.expenses, [{ description: "pharmacy" }, {
        description: "",
      }]),
      b.sees(app.expenses, [{ description: "" }, { description: "interview" }]),
      c.sees(app.expenses, [{
        description: "",
        amount: 42.5,
        category: "Health",
      }, { description: "", amount: 6.5, category: "Dining" }]),
      c.sees(app.totalSpent, 49),
      c.sees(app.spentByCategory, [{ category: "Health", spent: 42.5 }, {
        category: "Dining",
        spent: 6.5,
      }]),
      c.sees(app.budgets, [{ category: "Health", limit: 100 }]),
      c.sees(app.budgetStatus, [{ category: "Dining", spent: 6.5 }, {
        category: "Health",
        remaining: 57.5,
      }]),
      c.lacks(button("Add Expense")),
      c.sends(app.addExpense, { description: "Lunch", amount: 1 }).refused(
        "policy",
      ),
      b.presses(button("Remove expense 2")),
      a.sees(app.expenses, [{ description: "pharmacy" }]),
      b.sees(app.totalSpent, 42.5),
      b.lacks(button("Remove expense 1")),
      b.sends(
        app.removeExpense,
        ({ read }) => ({ expense: read(app.expenseRows)[0] }),
      ).refused("handler"),
      a.presses(button("Remove expense 1")),
      a.sees(app.expenses, []),
      a.sends(app.addExpense, {
        description: "New note",
        amount: 42.5,
        category: "Health",
      }),
      a.sees(app.expenses, [{ description: "New note" }]),
      b.sees(app.expenses, [{ description: "" }]),
    ];
  });
