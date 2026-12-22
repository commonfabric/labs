/** Sorts the distinct values of a stored field with no comparator. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./distinct-default-sort.tsx";

/** The default order is that of the strings. */
export const distinct = test("sorts distinct stored values", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    rows: [{ group: "pear" }, { group: "fig" }, { group: "pear" }],
  });
  return [
    owner.sees(subject.sorted, ["fig", "pear"]),
    owner.sees(subject.first, ["fig"]),
    owner.sees(subject.reversed, ["pear", "fig"]),
  ];
});
