/** Disables a top-level counter while either flag is set. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Subject from "./test-onclick-toplevel-disabled-working.tsx";

/** Synthetic activations must also obey the disabled state. */
export const clicks = test("guards increments for either busy flag", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ count: 0, pending: false, isProcessing: false });
  return [
    owner.sees(subject.name, "TEST: Top-level button - WORKING"),
    owner.sees(subject.count, 0),
    owner.sees(subject.disabled, false),
    owner.fills(control("status", "Current count: 0"), ""),
    owner.presses(button("Increment (WORKING)")),
    owner.sees(subject.count, 1),
    owner.fills(control("status", "Current count: 1"), ""),
    owner.presses(control("checkbox", "Simulate pending state")),
    owner.sees(subject.pending, true),
    owner.sees(subject.isProcessing, false),
    owner.sees(subject.disabled, true),
    owner.lacks(button("Increment (WORKING)")),
    owner.presses(button("Processing...")),
    owner.sees(subject.count, 1),
    owner.presses(control("checkbox", "Simulate pending state")),
    owner.presses(control("checkbox", "Simulate processing state")),
    owner.sees(subject.pending, false),
    owner.sees(subject.isProcessing, true),
    owner.sees(subject.disabled, true),
    owner.presses(button("Increment (WORKING)")),
    owner.sees(subject.count, 1),
    owner.presses(control("checkbox", "Simulate processing state")),
    owner.sees(subject.isProcessing, false),
    owner.sees(subject.disabled, false),
    owner.presses(button("Increment (WORKING)")),
    owner.sees(subject.count, 2),
    owner.fills(control("status", "Current count: 2"), ""),
  ];
});
