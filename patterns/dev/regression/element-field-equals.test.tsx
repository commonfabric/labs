/** Finds an entry whose item is the row sent in the event. */

import { button, test } from "@commonfabric/pattern-language/test";

import Subject from "./element-field-equals.tsx";

/** Identical item names do not share notes. */
export const identity =
  test("looks through a row field for the matching note", (t) => {
    const owner = t.owner("Ada");
    const subject = Subject({
      items: [{ name: "a" }, { name: "b" }, { name: "b" }],
    });
    return [
      owner.presses(button("First 0")),
      owner.presses(button("Second 1")),
      owner.presses(button("Match b 1")),
      owner.sees(subject.found, "second note"),
      owner.presses(button("Match b 2")),
      owner.sees(subject.found, "missing"),
    ];
  });
