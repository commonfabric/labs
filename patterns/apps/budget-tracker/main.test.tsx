/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Tests the budget summary through the installed pattern and its controls. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Tracker from "./main.tsx";

/** Expenses keep their first appearance order across updates to limits. */
export const summary =
  test("updates spending and highlights over-budget categories", (t) => {
    const a = t.owner("Ada");
    const app = Tracker({});
    return [
      a.sees(app.name, "Budget Tracker"),
      a.sees(app.expenses, []),
      a.sees(app.budgets, []),
      a.sees(app.totalSpent, 0),
      a.sees(
        control("status", "Total Spent").textContent,
        "Total Spent: $0.00",
      ),
      a.sends(app.addExpense, {
        description: "Groceries",
        amount: 40,
        category: "Food",
        date: "2026-11-01",
      }),
      a.sends(app.addExpense, { description: "Bus", amount: 2.5 }),
      a.sees(app.expenses, [{ description: "Groceries", date: "2026-11-01" }, {
        description: "Bus",
      }]),
      a.sees(app.totalSpent, 42.5),
      a.sees(control("note", "Food").textContent, "Food: $40.00"),
      a.sees(app.spentByCategory, [{ category: "Food", spent: 40 }, {
        category: "Other",
        spent: 2.5,
      }]),
      a.sends(app.setBudget, { category: "Food", limit: 30 }),
      a.sees(app.budgetStatus, [
        { category: "Food", limit: 30, remaining: -10 },
        {
          category: "Other",
          spent: 2.5,
        },
      ]),
      a.sees(
        control("status", "Total Spent").textContent,
        "Total Spent: $42.50",
      ),
      a.sees(control("status", "Food").style.backgroundColor, "#fee"),
      a.sees(
        control("status", "Food").textContent,
        "Food: $40.00 / $30 (133%)",
      ),
      a.sees(control("status", "Other").style.backgroundColor, "#efe"),
      a.sends(app.setBudget, { category: "Food", limit: 80 }),
      a.sees(app.budgetStatus, [{
        category: "Food",
        limit: 80,
        remaining: 40,
        percentUsed: 50,
      }, { category: "Other", spent: 2.5 }]),
      a.sees(control("status", "Food").style.backgroundColor, "#efe"),
      a.sends(app.removeBudget, { category: "Food" }),
      a.sees(app.budgets, []),
      a.sees(control("status", "Food").textContent, "Food: $40.00"),
    ];
  });

/** Valid drafts commit once and the two forms reset independently. */
export const forms =
  test("validates and clears drafts and removes selected rows", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const app = Tracker({});
    return [
      a.presses(button("Add Expense")),
      a.fills(field("Description"), " Coffee "),
      a.fills(field("Amount"), "a few"),
      a.fills(field("Category"), " "),
      b.sees(field("Description").value, ""),
      a.presses(button("Add Expense")),
      a.sees(app.expenses, []),
      a.sees(field("Description").value, " Coffee "),
      a.fills(field("Amount"), "4.5"),
      a.presses(button("Add Expense")),
      a.sees(app.expenses, [{
        description: "Coffee",
        amount: 4.5,
        category: "Other",
        date: "2023-11-14",
      }]),
      a.sees(field("Description").value, ""),
      a.sees(field("Amount").value, ""),
      a.sees(field("Category").value, "Other"),
      a.presses(button("Set Budget")),
      a.fills(field("Budget category"), " Food "),
      a.fills(field("Monthly limit"), "-5"),
      a.presses(button("Set Budget")),
      a.sees(app.budgets, []),
      a.sees(field("Monthly limit").value, "-5"),
      a.fills(field("Monthly limit"), "50"),
      a.presses(button("Set Budget")),
      a.sees(field("Budget category").value, ""),
      a.sees(field("Monthly limit").value, ""),
      a.sees(app.budgets, [{ category: "Food", limit: 50 }]),
      b.fills(field("Budget category"), "Food"),
      b.fills(field("Monthly limit"), "80"),
      b.presses(button("Set Budget")),
      a.sees(app.budgets, [{ category: "Food", limit: 80 }]),
      a.sees(app.budgetStatus, [{
        category: "Food",
        spent: 0,
        limit: 80,
        remaining: 80,
        percentUsed: 0,
      }, { category: "Other", spent: 4.5 }]),
      a.presses(button("Remove expense 1")),
      a.sees(app.expenses, []),
      a.sees(app.spentByCategory, []),
      b.presses(button("Remove budget Food")),
      a.sees(app.budgets, []),
      a.sees(app.budgetStatus, []),
    ];
  });

/** A reader sees totals, without any mutation controls or permission to write. */
export const access =
  test("admits writers and refuses reader and stranger edits", (t) => {
    const a = t.owner("Ada");
    const w = t.writer("Ben");
    const r = t.reader("Cam");
    const x = t.stranger("Dex");
    const app = Tracker({});
    return [
      w.sends(app.addExpense, { description: " Bus ", amount: 2.5 }),
      a.sends(app.setBudget, { category: "Other", limit: 0 }),
      r.sees(app.expenses, [{
        description: "Bus",
        amount: 2.5,
        category: "Other",
        date: "2023-11-14",
      }]),
      r.sees(app.totalSpent, 2.5),
      r.sees(app.budgetStatus, [{
        category: "Other",
        spent: 2.5,
        limit: 0,
        remaining: -2.5,
        percentUsed: undefined,
      }]),
      r.lacks(button("Add Expense")),
      r.lacks(button("Set Budget")),
      r.lacks(button("Remove expense 1")),
      r.lacks(button("Remove budget Other")),
      r.sends(app.addExpense, { description: "Tea", amount: 1 }).refused(
        "policy",
      ),
      r.sends(app.setBudget, { category: "Other", limit: 100 }).refused(
        "policy",
      ),
      r.sends(
        app.removeExpense,
        ({ read }) => ({ expense: read(app.expenseRows)[0] }),
      ).refused("policy"),
      r.sends(app.removeBudget, { category: "Other" }).refused("policy"),
      x.sends(app.addExpense, { description: "Milk", amount: 1 }).refused(
        "not-found",
      ),
      a.sees(app.totalSpent, 2.5),
    ];
  });

/** A category over the record key limit remains a single ordinary value. */
export const categories =
  test("preserves 1025 code points and structural names in ordered entries", (t) => {
    const a = t.owner("Ada");
    const app = Tracker({});
    return [
      a.sends(app.addExpense, {
        description: "Ledger",
        amount: 5,
        category:
          "ccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
      }),
      a.sends(app.addExpense, {
        description: "Lunch",
        amount: 20,
        category: "__proto__",
      }),
      a.sends(
        app.addExpense,
        ({ read }) => ({
          description: "Dinner",
          amount: 2,
          category: read(app.expenses)[0].category,
        }),
      ),
      a.sends(
        app.setBudget,
        ({ read }) => ({ category: read(app.expenses)[0].category, limit: 14 }),
      ),
      a.sees(app.totalSpent, 27),
      a.sees(
        app.spentByCategory,
        (
          { read },
        ) => [{ category: read(app.expenses)[0].category, spent: 7 }, {
          category: "__proto__",
          spent: 20,
        }],
      ),
      a.sees(app.spentByCategory, (rows) => rows[0].category.length === 1025),
      a.sees(
        app.budgetStatus,
        (
          { read },
        ) => [{ category: "__proto__", spent: 20 }, {
          category: read(app.expenses)[0].category,
          spent: 7,
          remaining: 7,
          percentUsed: 50,
        }],
      ),
      a.presses(button("Remove expense 1")),
      a.sees(
        app.spentByCategory,
        (
          { read },
        ) => [{ category: "__proto__", spent: 20 }, {
          category: read(app.expenses)[1].category,
          spent: 2,
        }],
      ),
    ];
  });

/** Seeded entries preserve order and empty categories share the default. */
export const seeded =
  test("groups default categories and removes only the selected expense", (t) => {
    const a = t.owner("Ada");
    const app = Tracker({
      expenses: [{
        description: "Book",
        amount: 8,
        category: "",
        date: "2026-08-01",
      }, {
        description: "Book",
        amount: 8,
        category: "Other",
        date: "2026-08-01",
      }],
      budgets: [{ category: "Rent", limit: 500 }, {
        category: "Other",
        limit: 8,
      }],
    });
    return [
      a.sees(app.spentByCategory, [{ category: "Other", spent: 16 }]),
      a.sees(app.budgetStatus, [{ category: "Other", percentUsed: 200 }, {
        category: "Rent",
        spent: 0,
        remaining: 500,
      }]),
      a.sends(
        app.removeExpense,
        ({ read }) => ({ expense: read(app.expenseRows)[0] }),
      ),
      a.sees(app.expenses, [{ category: "Other" }]),
      a.sees(app.budgetStatus, [{ category: "Other", percentUsed: 100 }, {
        category: "Rent",
        spent: 0,
      }]),
      a.sees(control("status", "Other").style.backgroundColor, "#efe"),
    ];
  });
