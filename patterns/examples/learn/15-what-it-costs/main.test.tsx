/** Checks the sums, the reading of a typed price, and trying a year without. */

import {
  button,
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
    ada.presses(button("Delete Gym")),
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
    ada.presses(button("Add to the list")),
    ada.sees(costs.subscriptions, [
      { name: "Comics", cents: 1990, every: "year", group: "Learning" },
    ]),
    ada.sees(costs.year, "€19.90"),
    ada.lacks(button("Add to the list")),
  ];
});

export const refuses = test("refuses a price that is no amount", (t) => {
  const ada = t.owner("Ada");
  const costs = WhatItCosts({ subscriptions: [] });
  return [
    ada.presses(button("Add one")),
    ada.fills(field("What you pay for"), "Comics"),
    ada.fills(field("Price in euros"), "12.999"),
    ada.presses(button("Add to the list")).refused("handler"),
    ada.fills(field("Price in euros"), "ten"),
    ada.presses(button("Add to the list")).refused("handler"),
    ada.sees(costs.subscriptions, []),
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
  ];
});
