/** The clock of a test starts on November 14, 2023, and only `wait` moves it. */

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
    ada.presses(control("form", "Put money in")),
    wait({ days: 6 }),
    ada.sees(page.forecast, "When will it be enough?"),
    wait({ days: 24 }),
    ada.sees(page.forecast, "Not in sight yet"),
    ada.fills(field("Amount in euros"), "200"),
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
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "20"),
    ada.fills(field("Day"), "2023-11-10"),
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "5"),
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
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Amount in euros"), "1,200"),
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Amount in euros"), "-5"),
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Amount in euros"), "0"),
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Amount in euros"), "40"),
    // The day after tomorrow has not begun anywhere.
    ada.fills(field("Day"), "2023-11-16"),
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Day"), "0023-11-14"),
    ada.presses(control("form", "Put money in")).refused("handler"),
    ada.fills(field("Day"), "2023-11-15"),
    ada.presses(button("Take out")).refused("handler"),
    ada.presses(control("form", "Put money in")),
    ada.sees(page.payments, [{ day: "November 15, 2023", amount: "€40.00" }]),
  ];
});

export const removes = test("removes a payment and takes it back", (t) => {
  const ada = t.owner("Ada");
  const page = SavingsGoal({});
  return [
    ada.fills(field("Amount in euros"), "40"),
    ada.fills(field("What from or what for"), " Birthday "),
    ada.fills(field("Day"), "2023-11-01"),
    ada.presses(control("form", "Put money in")),
    ada.fills(field("Amount in euros"), "30"),
    ada.presses(button("Take out")),
    ada.presses(button("Remove €40.00 of Nov 1, 2023")).refused("handler"),
    ada.presses(button("Remove −€30.00 of Nov 14, 2023")),
    ada.sees(page.balance, "€40.00"),
    ada.presses(button("Undo")),
    ada.sees(page.balance, "€10.00"),
    ada.sees(page.payments, [
      { day: "November 1, 2023", amount: "€40.00", note: "Birthday" },
      { day: "November 14, 2023", amount: "−€30.00" },
    ]),
  ];
});
