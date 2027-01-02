/** Only `wait` moves the clock of a test, so food grows old in these tests. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import UseItUp from "./main.tsx";

export const sorts = test("puts what expires first at the top", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.sees(fridge.unused, true),
    ada.presses(button("Put in Milk")),
    ada.presses(button("Put in Strawberries")),
    ada.sees(fridge.unused, false),
    ada.sees(fridge.shelf, [
      { name: "Strawberries", urgency: "soon", left: "3 days left" },
      { name: "Milk", urgency: "fine", left: "7 days left" },
    ]),
    ada.sees(fridge.advice, "Eat next: Strawberries"),
  ];
});

export const ages = test("grows more urgent as time passes", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.presses(button("Put in Chicken")),
    ada.sees(fridge.advice, "Eat next: Chicken"),
    wait({ hours: 36 }),
    ada.sees(fridge.advice, "Eat today: Chicken"),
    wait({ hours: 24 }),
    ada.sees(fridge.advice, "Look and smell first: Chicken"),
    ada.lacks(button("Chicken: eaten")),
    ada.presses(button("Change Chicken")),
    ada.presses(button("One day more for Chicken")),
    ada.sees(fridge.advice, "Eat today: Chicken"),
  ];
});

// The test begins in the middle of an hour. Food is over when an hour begins.
export const lastHour = test("counts the last hours", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.presses(button("Put in Fish")),
    ada.sees(fridge.shelf, [{ urgency: "today", left: "24 hours left" }]),
    wait({ hours: 23 }),
    ada.sees(fridge.shelf, [{ urgency: "today", left: "1 hour left" }]),
    wait({ hours: 1 }),
    ada.sees(fridge.shelf, [{ urgency: "over", left: "time is up" }]),
    wait({ hours: 1 }),
    ada.sees(fridge.shelf, [{ urgency: "over", left: "1 hour over" }]),
  ];
});

export const takesBack = test("takes back the last removal", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.presses(button("Put in Milk")),
    wait({ days: 2 }),
    ada.presses(button("Change Milk")),
    ada.presses(button("Milk: thrown away")),
    ada.sees(fridge.shelf, []),
    ada.sees(fridge.wasted, 1),
    ada.presses(button("Undo")),
    // The food keeps its own time and does not start again.
    ada.sees(fridge.shelf, [{ name: "Milk", left: "5 days left" }]),
    ada.sees(fridge.wasted, 0),
    ada.lacks(button("Undo")),
    ada.presses(button("Change Milk")),
    ada.presses(button("Milk: eaten")),
    ada.sees(fridge.eaten, 1),
  ];
});

export const oneAtATime = test("takes out one food at a time", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.presses(button("Put in Fish")),
    ada.presses(button("Put in Milk")),
    ada.presses(button("Change Fish")),
    ada.presses(button("Fish: eaten")),
    // Milk is now where Fish was, and it has no buttons yet.
    ada.lacks(button("Milk: eaten")),
    ada.sees(fridge.shelf, [{ name: "Milk" }]),
  ];
});

export const learns = test("offers new food as a button afterwards", (t) => {
  const ada = t.owner("Ada");
  const fridge = UseItUp({});
  return [
    ada.fills(
      field("Something else"),
      "Hummus with far more words than fit on one button",
    ),
    ada.presses(field("Something else")).refused("handler"),
    ada.fills(field("Something else"), "Hummus"),
    ada.presses(field("Something else")),
    ada.presses(button("Put in Hummus")),
    ada.sees(fridge.shelf, [
      { name: "Hummus", left: "3 days left" },
      { name: "Hummus", left: "3 days left" },
    ]),
  ];
});
