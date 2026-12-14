/** Exercises the roll verb and the rendered caption on the roll button. */

import { button, test } from "@commonfabric/pattern-language/test";

import DiceRoller from "./main.tsx";

/** A size override lasts for one roll. */
export const rolls =
  test("rolls two independent dice and overrides the d6 once", (t) => {
    const owner = t.owner("Ada");
    const d6 = DiceRoller({});
    const coin = DiceRoller({ sides: 2, label: "Coin" });
    return [
      owner.sees(d6.value, 1),
      owner.sees(d6.sides, 6),
      owner.sees(coin.sides, 2),
      owner.sends(d6.roll, {}),
      owner.sees(d6.value, (v) => v >= 1 && v <= 6),
      owner.sees(d6.value, (v) => v % 1 === 0),
      owner.sends(coin.roll, {}),
      owner.sees(coin.value, (v) => v >= 1 && v <= 2 && v % 1 === 0),
      owner.sends(d6.roll, { sides: 20 }),
      owner.sees(d6.value, (v) => v >= 1 && v <= 20 && v % 1 === 0),
      owner.sees(d6.sides, 6),
      owner.presses(button("Coin (d2) Roll", coin)),
      owner.sees(coin.name, (name) => name === "Coin: 1" || name === "Coin: 2"),
    ];
  });

/** Invalid sizes fall back to six and fractional faces round down. */
export const sizes =
  test("normalizes the size in both the caption and the roll", (t) => {
    const owner = t.owner("Ada");
    const invalid = DiceRoller({ sides: 0 });
    const single = DiceRoller({ sides: 1.9, value: 7 });
    return [
      owner.presses(button("Roll (d6) Roll", invalid)),
      owner.sees(invalid.value, (v) => v >= 1 && v <= 6 && v % 1 === 0),
      owner.presses(button("Roll (d1) Roll", single)),
      owner.sees(single.value, 1),
      owner.sees(single.sides, 1.9),
    ];
  });
