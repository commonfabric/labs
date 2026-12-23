/** Exports lists whose callbacks read state beside their own row. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./map-reads-state.tsx";

/** A change to the captured field updates every list that reads it. */
export const captured = test("follows a captured field", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    rows: [
      { name: "a", group: "x", rank: 1 },
      { name: "b", group: "y", rank: 2 },
      { name: "c", group: "x", rank: 3 },
    ],
  });
  return [
    owner.sees(subject.counts, ["2", "1", "2"]),
    owner.sees(subject.marked, ["a2", "b2", "c2"]),
    owner.sees(subject.markedAbove, ["b2", "c2"]),
    owner.sees(subject.below, 1),
    owner.sees(subject.any, true),
    owner.sees(subject.all, false),
    owner.sends(subject.setLimit, { limit: 3 }),
    owner.sees(subject.marked, ["a3", "b3", "c3"]),
    owner.sees(subject.markedAbove, ["c3"]),
    owner.sees(subject.below, 2),
    owner.sends(subject.setLimit, { limit: 4 }),
    owner.sees(subject.all, true),
  ];
});
