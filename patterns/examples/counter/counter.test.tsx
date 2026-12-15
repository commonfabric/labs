/** Checks the public verbs and the ordinal in the active view. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Counter from "./main.tsx";

/** Empty fills on unbound status nodes require a unique rendered text match. */
export const sequence =
  test("counts through zero and keeps instances separate", (t) => {
    const ada = t.owner("Ada");
    const a = Counter({});
    const b = Counter({ value: 5 });
    return [
      ada.sees(a.value, 0),
      ada.sees(b.value, 5),
      ada.fills(control("status", "Counter is the 0th number", a), ""),
      ada.sends(a.increment, {}),
      ada.sees(a.value, 1),
      ada.fills(control("status", "Counter is the 1st number", a), ""),
      ada.sends(a.increment, {}),
      ada.sees(a.value, 2),
      ada.sees(a.name, "Counter: 2"),
      ada.fills(control("status", "Counter is the 2nd number", a), ""),
      ada.sends(a.decrement, {}),
      ada.sees(a.value, 1),
      ada.sends(a.decrement, {}),
      ada.sends(a.decrement, {}),
      ada.sees(a.value, -1),
      ada.sends(b.decrement, {}),
      ada.sees(b.value, 4),
      ada.sends(b.increment, {}),
      ada.sees(b.value, 5),
      ada.sends(b.increment, {}),
      ada.sees(b.value, 6),
      ada.sees(a.value, -1),
    ];
  });

/** Writers operate the rendered controls and readers observe the same count. */
export const buttons =
  test("increments to third and decrements to second", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cam = t.reader("Cam");
    const c = Counter({ value: 2 });
    return [
      ben.presses(button("+ Increment")),
      cam.sees(c.value, 3),
      cam.sees(c.name, "Counter: 3"),
      cam.fills(control("status", "Counter is the 3rd number"), ""),
      ben.presses(button("- Decrement")),
      cam.sees(c.value, 2),
      cam.sends(c.increment, {}).refused("policy"),
      ada.sees(c.value, 2),
    ];
  });

/** The teens all take the same suffix. */
export const teens = test("uses th for eleven through thirteen", (t) => {
  const ada = t.owner("Ada");
  const c = Counter({ value: 11 });
  return [
    ada.fills(control("status", "Counter is the 11th number"), ""),
    ada.sends(c.increment, {}),
    ada.fills(control("status", "Counter is the 12th number"), ""),
    ada.sends(c.increment, {}),
    ada.fills(control("status", "Counter is the 13th number"), ""),
  ];
});
