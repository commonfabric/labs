/** Exercises shared counters through both verbs and buttons. */

import { button, test } from "@commonfabric/pattern-language/test";

import Counter from "./main.tsx";

/** Two counters keep their own step, bounds and value. */
export const bounds =
  test("steps past zero unless a bound stops the counter", (t) => {
    const owner = t.owner("Ada");
    const plain = Counter({});
    const bounded = Counter({ value: 5, step: 5, min: 0, max: 10 });
    return [
      owner.sees(plain.value, 0),
      owner.sees(plain.atMin, false),
      owner.sees(plain.atMax, false),
      owner.sends(plain.increment, {}),
      owner.sees(plain.value, 1),
      owner.sends(plain.decrement, {}),
      owner.sends(plain.decrement, {}),
      owner.sees(plain.value, -1),
      owner.sends(plain.reset, {}),
      owner.sees(plain.value, 0),
      owner.sees(bounded.value, 5),
      owner.sends(bounded.increment, {}),
      owner.sees(bounded.value, 10),
      owner.sees(bounded.atMax, true),
      owner.sends(bounded.increment, {}),
      owner.sees(bounded.value, 10),
      owner.sends(bounded.decrement, {}),
      owner.sends(bounded.decrement, {}),
      owner.sees(bounded.value, 0),
      owner.sees(bounded.atMin, true),
      owner.sends(bounded.decrement, {}),
      owner.sees(bounded.value, 0),
      owner.sees(plain.name, "Count: 0"),
      owner.sees(bounded.name, "Count: 0"),
    ];
  });

/** Writers share button updates and readers can observe the result. */
export const buttons =
  test("clamps overshoots and reset and rejects a reader write", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const score = Counter({
      label: "Score",
      value: 3,
      step: 5,
      min: 2,
      max: 7,
    });
    return [
      writer.presses(button("+")),
      owner.sees(score.name, "Score: 7"),
      owner.presses(button("−")),
      reader.sees(score.value, 2),
      reader.sends(score.increment, {}).refused("policy"),
      writer.sees(score.value, 2),
      owner.presses(button("+")),
      writer.presses(button("Reset")),
      reader.sees(score.value, 2),
    ];
  });

/** Each limit works independently, including a negative upper bound. */
export const oneSided =
  test("leaves the opposite end open with only one bound", (t) => {
    const owner = t.owner("Ada");
    const floor = Counter({ min: 2, value: 3, step: 4 });
    const ceiling = Counter({ max: -1, value: -3, step: 4 });
    return [
      owner.sends(floor.decrement, {}),
      owner.sees(floor.value, 2),
      owner.sees(floor.atMin, true),
      owner.sees(floor.atMax, false),
      owner.sends(floor.increment, {}),
      owner.sees(floor.value, 6),
      owner.sees(floor.atMin, false),
      owner.sends(ceiling.reset, {}),
      owner.sees(ceiling.value, -1),
      owner.sees(ceiling.atMax, true),
      owner.sees(ceiling.atMin, false),
      owner.sends(ceiling.decrement, {}),
      owner.sees(ceiling.value, -5),
      owner.sees(ceiling.atMax, false),
    ];
  });
