/** Presses the buttons of the page and checks what it says afterwards. */

import { button, test } from "@commonfabric/pattern-language/test";
import WaterGlass from "./main.tsx";

export const counts = test("counts glasses and takes one back", (t) => {
  const ada = t.owner("Ada");
  const day = WaterGlass({});
  return [
    ada.sees(day.glasses, 0),
    ada.lacks(button("Undo one")),
    ada.presses(button("Drink a glass")),
    ada.presses(button("Drink a glass")),
    ada.sees(day.message, "6 more to go."),
    ada.presses(button("Undo one")),
    ada.sees(day.glasses, 1),
    ada.presses(button("Start a new day")),
    ada.sees(day.glasses, 0),
  ];
});

export const reachesGoal = test("says when the goal is reached", (t) => {
  const ada = t.owner("Ada");
  const day = WaterGlass({ goal: 2 });
  return [
    ada.presses(button("Drink a glass")),
    ada.sees(day.message, "One more to go."),
    ada.presses(button("Drink a glass")),
    ada.sees(day.message, "That is enough for today. Well done."),
  ];
});

export const stopsAtZero = test("never counts below zero", (t) => {
  const ada = t.owner("Ada");
  const day = WaterGlass({});
  return [
    ada.sends(day.undo, undefined),
    ada.sees(day.glasses, 0),
  ];
});
