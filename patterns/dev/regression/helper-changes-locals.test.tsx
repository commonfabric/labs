/** Calls functions that change only their own locals from derived values. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./helper-changes-locals.tsx";

export const results = test("runs loops and pushes in a helper", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ words: ["fig", "pear", "fig"] });
  return [
    owner.sees(subject.joined, "fpf"),
    owner.sees(subject.marked, ["fig!", "pear!", "fig!"]),
    owner.sees(subject.counts, ["fig2", "pear1"]),
    owner.sees(subject.longest, 4),
  ];
});
