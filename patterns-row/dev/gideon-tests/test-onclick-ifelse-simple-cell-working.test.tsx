/** Switches a live increment button with a checkbox. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Subject from "./test-onclick-ifelse-simple-cell-working.tsx";

/** A newly displayed button must still reach the same counter. */
export const clicks = test("hides and restores the increment control", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ count: 0, showButton: true });
  return [
    owner.sees(subject.name, "TEST: ifElse with simple cell - WORKING"),
    owner.sees(subject.count, 0),
    owner.sees(subject.showButton, true),
    owner.lacks(control("note", "Button hidden by ifElse condition")),
    owner.presses(button("Increment (WORKING with ifElse)")),
    owner.sees(subject.count, 1),
    owner.fills(control("status", "Current count: 1"), ""),
    owner.presses(control("checkbox", "Show button")),
    owner.sees(subject.showButton, false),
    owner.lacks(button("Increment (WORKING with ifElse)")),
    owner.fills(control("note", "Button hidden by ifElse condition"), ""),
    owner.sees(subject.count, 1),
    owner.presses(control("checkbox", "Show button")),
    owner.sees(subject.showButton, true),
    owner.lacks(control("note", "Button hidden by ifElse condition")),
    owner.presses(button("Increment (WORKING with ifElse)")),
    owner.sees(subject.count, 2),
    owner.fills(control("status", "Current count: 2"), ""),
  ];
});
