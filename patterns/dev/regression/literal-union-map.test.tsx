/** Uses arrays whose callback returns one of two string literals. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./literal-union-map.tsx";

/** Each use reads the strings the callback returned. */
export const literals = test("reads mapped string literals", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ votes: [2, 1] });
  return [
    owner.sees(subject.joined, "keep,drop"),
    owner.sees(subject.first, "keep"),
    owner.sees(subject.mapped, "keep!,drop!"),
    owner.sees(subject.flat, "keep,next,drop,next"),
    owner.sees(subject.sorted, "drop,keep"),
    owner.sees(subject.assigned, ["keep", "drop"]),
    owner.sees(subject.records, [{ label: "keep" }, { label: "drop" }]),
    owner.sees(subject.spread, ["keep", "drop", "end"]),
  ];
});
