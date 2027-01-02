/** Rolls until the die refuses, and starts the next evening. */

import { button, test } from "@commonfabric/pattern-language/test";
import DinnerDice from "./main.tsx";

// A test cannot know which face comes up, so it checks what every roll keeps.
export const rolls = test("a roll chooses one of the six dinners", (t) => {
  const ada = t.owner("Ada");
  const dice = DinnerDice({});
  return [
    ada.sees(dice.dinner, ""),
    ada.presses(button("Roll the die")),
    ada.sees(dice.face, (face) => face >= 1 && face <= 6 && face % 1 === 0),
    ada.sees(dice.dinner, (dinner) => dinner !== ""),
    ada.sees(dice.hint, "Not in the mood? 2 rolls left."),
  ];
});

export const rollsAgain = test("a second roll gives another dinner", (t) => {
  const ada = t.owner("Ada");
  const dice = DinnerDice({ face: 6, rolls: 1 });
  return [
    ada.sees(dice.dinner, "Potato leek gratin"),
    ada.presses(button("Roll the die")),
    ada.sees(dice.face, (face) => face >= 1 && face <= 5),
  ];
});

export const refuses = test("refuses a fourth roll", (t) => {
  const ada = t.owner("Ada");
  const dice = DinnerDice({ face: 3, rolls: 3 });
  return [
    ada.sends(dice.roll, undefined).refused("handler"),
    ada.sees(dice.dinner, "Lentil soup"),
    ada.presses(button("Start the next evening")),
    ada.sees(dice.dinner, ""),
    ada.presses(button("Roll the die")),
    ada.sees(dice.dinner, (dinner) => dinner !== ""),
  ];
});
