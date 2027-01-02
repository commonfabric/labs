/** Checks the sums, the reading of a typed price, and trying a year without. */

import {
  button,
  control,
  field,
  including,
  test,
} from "@commonfabric/pattern-language/test";
import WhatItCosts from "./main.tsx";

export const sums = test("adds up a year and each group", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({});
  return [
    ada.sees(costs.year, "€2,262.83"),
    ada.sees(costs.groups, [
      { group: "Home", year: "€1,168.80" },
      { group: "Fun", year: "€299.76" },
      { group: "Health", year: "€414.00" },
      { group: "Learning", year: "€308.39" },
      { group: "Computer", year: "€71.88" },
    ]),
  ];
});

export const without = test("shows a year without the gym", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({});
  return [
    ada.presses(button("Without Gym")),
    ada.sees(costs.year, "€1,848.83"),
    ada.presses(button("Without Gym")),
    ada.sees(costs.year, "€2,262.83"),
    ada.lacks(button("Delete Gym")),
    ada.presses(button("Delete one")),
    ada.presses(button("Delete Gym")),
    // The row that moves up has no such button.
    ada.lacks(button("Delete Music")),
    ada.sees(costs.year, "€1,848.83"),
  ];
});

export const adds = test("reads a price with a comma and adds it", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({ subscriptions: [] });
  return [
    ada.presses(button("Add one")),
    ada.fills(field("What you pay for"), " Comics "),
    ada.fills(field("Price in euros"), "€ 19,9"),
    ada.presses(button("a year")),
    ada.presses(button("Learning")),
    ada.presses(control("form", "Add a subscription")),
    ada.sees(costs.subscriptions, [
      { name: "Comics", cents: 1990, every: "year", group: "Learning" },
    ]),
    ada.sees(costs.year, "€19.90"),
    ada.lacks(control("form", "Add a subscription")),
  ];
});

export const refuses = test("refuses a price that is no amount", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({ subscriptions: [] });
  return [
    ada.presses(button("Add one")),
    ada.fills(field("What you pay for"), "Comics"),
    ada.fills(field("Price in euros"), "12.999"),
    ada.presses(control("form", "Add a subscription")).refused("handler"),
    ada.fills(field("Price in euros"), "1€2"),
    ada.presses(control("form", "Add a subscription")).refused("handler"),
    ada.fills(field("Price in euros"), "ten"),
    ada.presses(control("form", "Add a subscription")).refused("handler"),
    ada.fills(field("Price in euros"), "10000"),
    ada.presses(control("form", "Add a subscription")).refused("handler"),
    ada.sees(costs.subscriptions, []),
  ];
});

export const large = test("writes a comma before every three digits", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({
    subscriptions: [
      { name: "Yacht", group: "Fun", cents: 999999, every: "week" },
      { name: "Crew", group: "Fun", cents: 999999, every: "week" },
      { name: "Flag", group: "Fun", cents: 5, every: "year" },
    ],
  });
  return [ada.sees(costs.year, "€1,039,999.01")];
});

export const together = test("two people leave out the same row", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const costs = WhatItCosts({});
  return [
    // Both pages showed the row as kept, so both presses send the same value.
    ada.sends(
      costs.tryWithout,
      ({ read }) => ({ row: read(costs.subscriptions)[5], without: true }),
    ),
    ben.sends(
      costs.tryWithout,
      ({ read }) => ({ row: read(costs.subscriptions)[5], without: true }),
    ),
    ada.sees(costs.year, "€1,848.83"),
  ];
});

export const sorts = test("lists the most expensive first", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({});
  return [
    ada.sends(costs.show, { group: "Home" }),
    // Coffee costs less than the others each time, but it is paid each week.
    ada.sees(costs.listed, ["Internet", "Coffee beans", "Phone"]),
  ];
});

export const filters = test("lists one group", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({});
  return [
    ada.sends(costs.show, { group: "Health" }),
    ada.presses(button("Without Gym")),
    ada.lacks(button("Without Music")),
    ada.sees(
      costs.subscriptions,
      including([{ name: "Gym", without: true }]),
    ),
    // The form starts with the group that is listed.
    ada.presses(button("Add one")),
    ada.fills(field("What you pay for"), "Yoga"),
    ada.fills(field("Price in euros"), "40 €"),
    ada.presses(control("form", "Add a subscription")),
    ada.sees(
      costs.subscriptions,
      including([{ name: "Yoga", group: "Health", cents: 4000 }]),
    ),
  ];
});
