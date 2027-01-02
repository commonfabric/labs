/** Plans dinners with the buttons and with the verbs that a drag sends. */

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
      meals.week,
      including([{ evening: "Tuesday", dinner: "Green curry" }]),
    ),
    ada.lacks(button("Put here, Thursday")),
  ];
});

/** A test cannot drag. It sends what the start of the drag and the drop send. */
export const drag = test("two dinners change places", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Move Lentil soup")),
    ada.sends(meals.putDown, { place: "Friday" }),
    ada.sees(
      meals.week,
      including([
        { evening: "Monday", dinner: "Homemade pizza" },
        { evening: "Friday", dinner: "Lentil soup" },
      ]),
    ),
  ];
});

export const fromIdeas = test("an idea sends the planned dinner back", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.sends(
      meals.pickUp,
      ({ read }) => ({ dinner: read(meals.ideas)[0] }),
    ),
    ada.presses(button("Swap with Lentil soup, Monday")),
    ada.sees(
      meals.week,
      including([{ evening: "Monday", dinner: "Mushroom risotto" }]),
    ),
    ada.sees(meals.ideas, including([{ name: "Lentil soup" }])),
  ];
});

export const cancels = test("a second press on the dinner cancels", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Move Lentil soup")),
    ada.presses(button("Move Lentil soup")),
    ada.sends(meals.putDown, { place: "Sunday" }),
    ada.sees(
      meals.week,
      including([{ evening: "Monday", dinner: "Lentil soup" }]),
    ),
  ];
});

export const adds = test("adds a dinner and deletes it again", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.fills(field("Name of a dinner"), "  Dumplings "),
    ada.presses(field("Name of a dinner")),
    ada.sees(meals.ideas, including([{ name: "Dumplings" }])),
    ada.presses(button("Move Dumplings")),
    ada.presses(button("Delete Dumplings")),
    ada.lacks(button("Move Dumplings")),
    ada.sends(meals.addIdea, { message: "  " }).refused("handler"),
  ];
});

export const clears = test("clears the week", (t) => {
  const ada = t.owner("Ada");
  const meals = WeekOfMeals({});
  return [
    ada.presses(button("Clear the week")),
    ada.sees(meals.ideas, (rows) => rows.length === 9),
    ada.lacks(button("Clear the week")),
  ];
});
