/** Exercises the declared output through the displayed number. */

import { button, test } from "@commonfabric/pattern-language/test";

import OutputSchema from "./main.tsx";

/** Each click requires the button to display the preceding result. */
export const clicks = test("increments the number on the button", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const reader = t.reader("Cam");
  const subject = OutputSchema({ value: 4 });
  return [
    owner.sees(subject.value, 4),
    owner.presses(button("4")),
    owner.sees(subject.value, 5),
    owner.lacks(button("4")),
    writer.presses(button("5")),
    reader.sees(subject.value, 6),
    reader.sends(subject.increment, {}).refused("policy"),
    owner.sees(subject.value, 6),
  ];
});

/** A headless increment and a click use the same defaulted value. */
export const defaults =
  test("starts at zero when the input is omitted", (t) => {
    const owner = t.owner("Ada");
    const subject = OutputSchema({});
    return [
      owner.sees(subject.name, "pattern output issue"),
      owner.sees(subject.value, 0),
      owner.sends(subject.increment, {}),
      owner.presses(button("1")),
      owner.sees(subject.value, 2),
    ];
  });
