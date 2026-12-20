/** Reads sorted row copies both locally and in a helper. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./spread-copy-read.tsx";

/** Sorting either copy leaves the source in insertion order. */
export const copies = test("keeps names across copies and a lookup", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    rows: [{ id: 2, name: "B" }, { id: 1, name: "A" }],
  });
  return [
    owner.sees(subject.fromLocal, "A,B"),
    owner.sees(subject.fromHelper, "A,B"),
    owner.sees(subject.besideLookup, "1:B,A"),
  ];
});
