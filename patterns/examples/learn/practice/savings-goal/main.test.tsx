/**
 * The clock of a test starts on November 14, 2023, which is the day 19675, and
 * only `wait` moves it.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import SavingsGoal from "./main.tsx";

export const example = test("starts with an example", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({});
  return [
    ada.sees(page.balance, "€640.00"),
    // €390 came in 120 days. The other €560 take 172.3 more, so 173.
    ada.sees(page.forecast, "Reached by May 5, 2024"),
    ada.sees(page.pace, "if it goes on with €98.85 a month"),
    ada.fills(field("Amount in euros"), "12,5"),
    ada.presses(button("Put in")),
    // In a browser, the same press also submits the form, and that empties it.
    ada.presses(control("form", "Put money in")),
    ada.sees(page.balance, "€12.50"),
    ada.sees(page.isExample, false),
  ];
});

export const pace = test("moves the day when money goes out", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({ goal: 100000 });
  return [
    ada.fills(field("Amount in euros"), "400"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    wait({ days: 6 }),
    ada.sees(page.forecast, "When will it be enough?"),
    wait({ days: 24 }),
    ada.sees(page.forecast, "Not in sight yet"),
    ada.fills(field("Amount in euros"), "200"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    // €200 in 30 days: the missing €400 take 60 days from December 14.
    ada.sees(page.forecast, "Reached by February 12, 2024"),
    ada.sees(page.pace, "if it goes on with €202.78 a month"),
    ada.fills(field("Amount in euros"), "50"),
    ada.presses(button("Take out")),
    // €150 in 30 days: the missing €450 take 90 days.
    ada.sees(page.balance, "€550.00"),
    ada.sees(page.forecast, "Reached by March 13, 2024"),
    ada.fills(field("Amount in euros"), "150"),
    ada.presses(button("Take out")),
    ada.sees(page.forecast, "Not in sight yet"),
  ];
});

export const reached = test("keeps the day on which it was enough", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({ goal: 5000 });
  return [
    ada.fills(field("Amount in euros"), "30"),
    ada.fills(field("Day"), "2023-11-01"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "20"),
    ada.fills(field("Day"), "2023-11-10"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "5"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    ada.sees(page.forecast, "Reached on November 10, 2023"),
    ada.fills(field("What it costs, in euros"), "1000"),
    // €25 in 13 days: the missing €945 take 491.4 days, so 492.
    ada.sees(page.forecast, "Reached by March 20, 2025"),
  ];
});

export const refuses = test("refuses what cannot be right", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({});
  return [
    ada.presses(button("Put in")).refused("handler"),
    ada.fills(field("Amount in euros"), "1,200"),
    ada.presses(button("Put in")).refused("handler"),
    ada.fills(field("Amount in euros"), "-5"),
    ada.presses(button("Put in")).refused("handler"),
    ada.fills(field("Amount in euros"), "0"),
    ada.presses(button("Put in")).refused("handler"),
    ada.fills(field("Amount in euros"), "40"),
    // The day after tomorrow has not begun anywhere.
    ada.fills(field("Day"), "2023-11-16"),
    ada.presses(button("Put in")).refused("handler"),
    // The same press submits the form in a browser. The amount stays.
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Day"), "0023-11-14"),
    ada.presses(button("Put in")).refused("handler"),
    ada.fills(field("Day"), "2023-11-15"),
    ada.presses(button("Take out")).refused("handler"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    ada.sees(page.payments, [{ day: 19676, cents: 4000 }]),
  ];
});

export const removes = test("removes a payment and takes it back", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({});
  return [
    ada.fills(field("Amount in euros"), "40"),
    ada.fills(field("What from or what for"), " Birthday "),
    ada.fills(field("Day"), "2023-11-01"),
    ada.presses(button("Put in")),
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "30"),
    ada.presses(button("Take out")),
    ada.presses(button("Remove €40.00 of Nov 1, 2023")).refused("handler"),
    ada.presses(button("Remove −€30.00 of Nov 14, 2023")),
    ada.sees(page.balance, "€40.00"),
    ada.presses(button("Undo")),
    ada.sees(page.balance, "€10.00"),
    ada.sees(page.payments, [
      { day: 19662, cents: 4000, note: "Birthday" },
      { day: 19675, cents: -3000 },
    ]),
    // Another withdrawal leaves too little money for the first one.
    ada.presses(button("Remove −€30.00 of Nov 14, 2023")),
    ada.fills(field("Amount in euros"), "20"),
    ada.presses(button("Take out")),
    ada.presses(button("Undo")).refused("handler"),
  ];
});

export const many = test("shows many payments in parts", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({
    payments: [
      { day: 19601, cents: 101, note: "" },
      { day: 19602, cents: 102, note: "" },
      { day: 19603, cents: 103, note: "" },
      { day: 19604, cents: 104, note: "" },
      { day: 19605, cents: 105, note: "" },
      { day: 19606, cents: 106, note: "" },
      { day: 19607, cents: 107, note: "" },
      { day: 19608, cents: 108, note: "" },
      { day: 19609, cents: 109, note: "" },
      { day: 19610, cents: 110, note: "" },
      { day: 19611, cents: 111, note: "" },
      { day: 19612, cents: 112, note: "" },
      { day: 19613, cents: 113, note: "" },
    ],
  });
  return [
    ada.sees(page.balance, "€13.91"),
    ada.sees(button("Remove €1.13 of Sep 13, 2023").count, 1),
    ada.sees(button("Remove €1.02 of Sep 2, 2023").count, 1),
    ada.lacks(button("Remove €1.01 of Sep 1, 2023")),
    ada.lacks(button("Newer")),
    ada.presses(button("Older")),
    // The second of two quick presses finds nothing older.
    ada.sends(page.turn, { by: 12 }),
    ada.lacks(button("Older")),
    ada.lacks(button("Remove €1.02 of Sep 2, 2023")),
    ada.presses(button("Remove €1.01 of Sep 1, 2023")),
    // Nothing is left here, and the way back stays.
    ada.presses(button("Newer")),
    ada.sees(button("Remove €1.13 of Sep 13, 2023").count, 1),
  ];
});

export const strange = test("stays at the first page of the list", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({});
  return [
    ada.sends(page.turn, { by: -5 }),
    ada.sends(page.turn, { by: 1000 }),
    ada.sees(page.payments, []),
  ];
});
