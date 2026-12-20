/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Exercises custom dice, both fixed dice and the report snapshot. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Dice from "./main.tsx";

/** Each face is an integer, including on fallback and fractional rolls. */
export const bounds =
  test("rolls within the requested or default bounds", (t) => {
    const owner = t.owner("Ada");
    const die = Dice({});
    return [
      owner.sees(die.name, "Dice Roller"),
      owner.sees(die.value, 1),
      owner.sends(die.roll, {}),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 6),
      owner.sends(die.roll, { sides: 20 }),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 20),
      owner.sends(die.roll, { sides: -3 }),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 6),
      owner.sends(die.roll, { sides: 0 }),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 6),
      owner.sends(die.roll, { sides: 1.9 }),
      owner.sees(die.value, 1),
      owner.sees(die.something, { nested: "a secret surprise!" }),
    ];
  });

/** A roll updates the live result independently of the report. */
export const buttons =
  test("checks the current face and keeps it until the next check", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const die = Dice({ value: 21 });
    return [
      owner.sees(die.value, 21),
      writer.presses(button("Roll D20")),
      reader.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 20),
      reader.sees(control("status", "Report").textContent, ""),
      writer.presses(button("Check value")),
      reader.sees(
        control("status", "Report").textContent,
        ({ read }) => "Current die value is " + read(die.face),
      ),
      writer.presses(button("Roll D6")),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 6),
      reader.sees(
        control("status", "Result").textContent,
        ({ read }) => "Current value: " + read(die.face),
      ),
      reader.sends(die.roll, { sides: 20 }).refused("policy"),
    ];
  });

/** The initial face lies outside a six-sided die's range. */
export const snapshot =
  test("retains the checked face through another roll", (t) => {
    const owner = t.owner("Ada");
    const die = Dice({ value: 15 });
    return [
      owner.sees(control("status", "Result").textContent, "Current value: 15"),
      owner.presses(button("Check value")),
      owner.sees(
        control("status", "Report").textContent,
        "Current die value is 15",
      ),
      owner.presses(button("Roll D6")),
      owner.sees(die.value, (n) => n % 1 === 0 && n >= 1 && n <= 6),
      owner.sees(
        control("status", "Report").textContent,
        "Current die value is 15",
      ),
      owner.sends(die.roll, { sides: 1 }),
      owner.presses(button("Check value")),
      owner.sees(control("status", "Result").textContent, "Current value: 1"),
      owner.sees(
        control("status", "Report").textContent,
        "Current die value is 1",
      ),
    ];
  });
