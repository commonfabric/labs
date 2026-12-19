/** Verifies the ledger's budget, cent rounding and row identity. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import BoundAmountLedger from "./bound.tsx";
import AmountLedger from "./main.tsx";

/** Totals and both visible budget branches follow changes to the shared rows. */
export const budget =
  test("rounds additions and shows the balance as spending changes", (t) => {
    const a = t.owner("Ada");
    const ledger = AmountLedger({ budget: 500 });
    const free = AmountLedger({});
    return [
      a.sees(ledger.total, 0),
      a.sees(ledger.entryCount, 0),
      a.sees(ledger.overBudget, false),
      a.sends(ledger.addEntry, { label: "Hotel", amount: 420 }),
      a.sees(ledger.total, 420),
      a.sees(ledger.formattedTotal, "$420.00"),
      a.sees(ledger.remaining, 80),
      a.sends(ledger.addEntry, { label: "Groceries", amount: 86.4 }),
      a.sees(ledger.total, 506.4),
      a.sees(ledger.formattedTotal, "$506.40"),
      a.sees(ledger.remaining, -6.4),
      a.sees(ledger.overBudget, true),
      a.sends(ledger.addEntry, { label: "   ", amount: 10 }),
      a.sees(ledger.entryCount, 2),
      a.sends(
        ledger.removeEntry,
        ({ read }) => ({ entry: read(ledger.entries)[0] }),
      ),
      a.sees(ledger.entryCount, 1),
      a.sees(ledger.total, 86.4),
      a.sends(free.addEntry, { label: "a", amount: 0.1 }),
      a.sends(free.addEntry, { label: "b", amount: 0.2 }),
      a.sees(free.total, 0.3),
      a.sees(free.formattedTotal, "$0.30"),
      a.sees(free.overBudget, false),
      a.sees(free.remaining, 0),
      // The status has no input binding. An empty fill requires its exact text.
      a.fills(control("status", "Left $413.60", ledger), ""),
      a.sees(ledger.name, "Expenses: $86.40"),
      a.sends(ledger.addEntry, { label: "Flights", amount: 500 }),
      a.fills(control("status", "Over budget by $86.40", ledger), ""),
      a.presses(button("Remove 1: Groceries", ledger)),
      a.sees(ledger.entryCount, 1),
      a.presses(button("Add", ledger)),
      a.sees(ledger.entryCount, 1),
      a.sees(ledger.labels, ["Flights"]),
    ];
  });

/** Both removal paths update the supplied collection and its total. */
export const seeded = test("removes a seeded entry", (t) => {
  const a = t.owner("Ada");
  const app = BoundAmountLedger({
    entries: [{ label: "Bread", amount: 4 }, { label: "Cheese", amount: 6 }],
  });
  const external = BoundAmountLedger({
    entries: [{ label: "Bread", amount: 4 }, { label: "Cheese", amount: 6 }],
  });
  return [
    a.sees(app.labels, ["Bread", "Cheese"]),
    a.sees(app.total, 10),
    a.presses(button("Remove 1: Bread", app)),
    a.sees(app.labels, ["Cheese"]),
    a.sees(app.entryCount, 1),
    a.sees(app.total, 6),
    a.sends(
      external.removeEntry,
      ({ read }) => ({ entry: read(external.entries)[0] }),
    ),
    a.sees(external.labels, ["Cheese"]),
    a.sees(external.total, 6),
  ];
});

/** Each session holds its own addition by reference, even for equal values. */
export const duplicate = test("keeps the first Milk", (t) => {
  const a = t.owner("Ada");
  const b = a.session("Other");
  const app = BoundAmountLedger({ entries: [] });
  return [
    a.sends(app.addEntry, { label: "Milk", amount: 3.5 }),
    b.sends(app.addEntry, { label: "Milk", amount: 3.5 }),
    a.sees(app.latestIndex, 0),
    b.sees(app.latestIndex, 1),
    a.presses(button("Remove 2: Milk")),
    a.sees(app.entryCount, 1),
    b.sees(app.total, 3.5),
    a.sees(app.latestIndex, 0),
    b.sees(app.latestIndex, -1),
  ];
});

/** A host can supply amounts with fractions of a cent. */
export const rounding = test("rounds the displayed row and total", (t) => {
  const a = t.owner("Ada");
  const app = BoundAmountLedger({ entries: [{ label: "Odd", amount: 0.015 }] });
  return [
    a.sees(app.formattedTotal, "$0.02"),
    a.fills(control("note", "$0.02"), ""),
    a.fills(control("status", "Total $0.02"), ""),
    a.lacks(control("note", "$0.01")),
    a.lacks(control("status", "Total $0.01")),
  ];
});

/** Separate drafts feed one ledger that only writers can change. */
export const drafts =
  test("isolates drafts, clears the form and refuses reader writes", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Cam");
    const app = AmountLedger({ label: "Trip", currencySymbol: "€" });
    return [
      a.fills(field("Label"), "  Museum "),
      a.fills(field("Amount"), "3.456"),
      b.fills(field("Label"), "Map"),
      b.fills(field("Amount"), "2"),
      a.presses(button("Add")),
      a.presses(button("Add")),
      r.sees(app.name, "Trip: €3.46"),
      b.presses(button("Add")),
      r.sees(app.labels, ["Museum", "Map"]),
      r.sends(app.removeEntry, ({ read }) => ({ entry: read(app.entries)[0] }))
        .refused("policy"),
      r.sends(app.addEntry, { label: "Bus", amount: 4 }).refused("policy"),
      a.sees(app.total, 5.46),
    ];
  });
