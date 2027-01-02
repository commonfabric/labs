/** Plans dinners with the buttons and with the event that a drop sends. */

import {
  button,
  field,
  including,
  test,
} from "@commonfabric/pattern-language/test";
import WeekOfMeals from "./main.tsx";

export const buttons = test("moves a dinner with the buttons", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.lacks(button("Put here, Tuesday")),
    ada.presses(button("Move Green curry")),
    ada.presses(button("Put here, Tuesday")),
    ada.sees(
      meals.dinners,
      including([{ name: "Green curry", evening: "Tuesday" }]),
    ),
    ada.lacks(button("Put here, Thursday")),
  ];
});

/** A test cannot drag. It sends what a drop sends. */
export const drop = test("two dinners change places", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.sends(
      meals.plan,
      ({ read }) => ({ dinner: read(meals.dinners)[0], evening: "Friday" }),
    ),
    ada.sees(
      meals.dinners,
      including([
        { name: "Lentil soup", evening: "Friday" },
        { name: "Homemade pizza", evening: "Monday" },
      ]),
    ),
  ];
});

export const replaces = test("a new dinner takes the place of another", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Move Mushroom risotto")),
    ada.presses(button("Swap with Lentil soup, Monday")),
    ada.sees(
      meals.dinners,
      (rows) =>
        rows.some((row) =>
          row.name === "Mushroom risotto" && row.evening === "Monday"
        ) &&
        rows.some((row) =>
          row.name === "Lentil soup" && row.evening === undefined
        ),
    ),
  ];
});

export const same = test("a dinner can be dropped where it was", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.sends(
      meals.plan,
      ({ read }) => ({ dinner: read(meals.dinners)[0], evening: "Monday" }),
    ),
    ada.sees(
      meals.dinners,
      including([{ name: "Lentil soup", evening: "Monday" }]),
    ),
  ];
});

export const cancels = test("cancels, and takes a dinner off the week", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Move Lentil soup")),
    ada.presses(button("Cancel")),
    ada.lacks(button("Put here, Sunday")),
    ada.presses(button("Move Lentil soup")),
    ada.presses(button("Take it off the week")),
    ada.sees(
      meals.dinners,
      (rows) => rows.filter((row) => row.evening !== undefined).length === 2,
    ),
  ];
});

export const adds = test("adds a dinner and deletes it again", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.fills(field("Name of a dinner"), "  Dumplings "),
    ada.presses(field("Name of a dinner")),
    ada.sees(meals.dinners, including([{ name: "Dumplings" }])),
    ada.presses(button("Move Dumplings")),
    ada.presses(button("Delete it")),
    ada.lacks(button("Move Dumplings")),
    ada.sends(meals.add, { message: "  " }).refused("handler"),
  ];
});

export const clears = test("clears the week", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Clear the week")),
    ada.sees(
      meals.dinners,
      (rows) => rows.every((row) => row.evening === undefined),
    ),
    ada.lacks(button("Clear the week")),
  ];
});
