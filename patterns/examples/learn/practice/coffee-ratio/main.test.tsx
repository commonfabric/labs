/** Weighs coffee, chooses a strength and goes through the pour. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import CoffeeRatio from "./main.tsx";

export const weighs = test("finds the water for the coffee", (t) => {
  const ada = t.owner("Ada");
  const cup = CoffeeRatio({});
  return [
    ada.sees(cup.water, 288),
    ada.presses(button("Strong")),
    ada.sees(cup.water, 270),
    ada.fills(field("Grams of coffee"), "12.5"),
    ada.sees(cup.water, 188),
    ada.presses(button("Light")),
    ada.sees(cup.water, 213),
  ];
});

export const pours = test("leads through the pour and stops", (t) => {
  const ada = t.owner("Ada");
  const cup = CoffeeRatio({});
  return [
    ada.lacks(button("Start again")),
    ada.sees(cup.scale, 36),
    ada.presses(button("Next step")),
    ada.sees(cup.scale, 173),
    ada.presses(button("Next step")),
    ada.sees(cup.scale, 288),
    ada.presses(button("Next step")),
    ada.sees(cup.step, 4),
    ada.sees(cup.scale, 288),
    ada.lacks(button("Next step")),
    ada.sends(cup.nextStep, undefined),
    ada.sees(cup.step, 4),
    ada.presses(button("Start again")),
    ada.sees(cup.step, 1),
  ];
});

export const needsNumber = test("waits for an amount to brew with", (t) => {
  const ada = t.owner("Ada");
  const cup = CoffeeRatio({});
  return [
    ada.fills(field("Grams of coffee"), ""),
    ada.sees(cup.water, undefined),
    ada.lacks(button("Next step")),
    ada.fills(field("Grams of coffee"), "a spoon"),
    ada.sees(cup.water, undefined),
    ada.fills(field("Grams of coffee"), "-18"),
    ada.sees(cup.water, undefined),
    ada.fills(field("Grams of coffee"), "101"),
    ada.sees(cup.water, undefined),
    ada.fills(field("Grams of coffee"), "100"),
    ada.sees(cup.water, 1600),
    ada.fills(field("Grams of coffee"), "5"),
    ada.sees(cup.water, 80),
  ];
});

export const ownCup = test("keeps the cup of each person apart", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const cup = CoffeeRatio({});
  return [
    ben.fills(field("Grams of coffee"), "30"),
    ben.presses(button("Next step")),
    ben.sees(cup.water, 480),
    ben.sees(cup.step, 2),
    ada.sees(cup.water, 288),
    ada.sees(cup.step, 1),
  ];
});
