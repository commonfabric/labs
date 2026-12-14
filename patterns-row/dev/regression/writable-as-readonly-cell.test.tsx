/** Reads the same writable list in a helper, a child and a handler. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./writable-as-readonly-cell.tsx";

/** Two appends reach both reads and the fourth append is refused. */
export const sizes = test("reads shared sizes and caps the list", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sees(subject.fromHelper, 0),
    owner.sees(subject.fromPattern, 0),
    owner.sends(subject.add, { row: "a" }),
    owner.sends(subject.add, { row: "b" }),
    owner.sees(subject.fromHelper, 2),
    owner.sees(subject.fromPattern, 2),
    owner.sends(subject.record, {}),
    owner.sees(subject.recorded, 2),
    owner.sends(subject.add, { row: "c" }),
    owner.sends(subject.add, { row: "d" }),
    owner.sees(subject.rows, ["a", "b", "c"]),
  ];
});
