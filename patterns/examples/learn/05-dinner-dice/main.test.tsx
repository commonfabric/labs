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

// Each face has a die of its own, because one roll could differ by luck.
export const rollsAgain = test("a second roll gives another dinner", (t) => {
  const ada = t.owner("Ada");
  const one = DinnerDice({ face: 1, rolls: 1 });
  const two = DinnerDice({ face: 2, rolls: 1 });
  const three = DinnerDice({ face: 3, rolls: 1 });
  const four = DinnerDice({ face: 4, rolls: 1 });
  const five = DinnerDice({ face: 5, rolls: 1 });
  const six = DinnerDice({ face: 6, rolls: 1 });
  return [
    ada.sees(six.dinner, "Potato leek gratin"),
    ada.sends(one.roll, undefined),
    ada.sends(two.roll, undefined),
    ada.sends(three.roll, undefined),
    ada.sends(four.roll, undefined),
    ada.sends(five.roll, undefined),
    ada.sends(six.roll, undefined),
    ada.sees(one.face, (face) => face >= 2 && face <= 6),
    ada.sees(two.face, (face) => face >= 1 && face <= 6 && face !== 2),
    ada.sees(three.face, (face) => face >= 1 && face <= 6 && face !== 3),
    ada.sees(four.face, (face) => face >= 1 && face <= 6 && face !== 4),
    ada.sees(five.face, (face) => face >= 1 && face <= 6 && face !== 5),
    ada.sees(six.face, (face) => face >= 1 && face <= 5),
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
