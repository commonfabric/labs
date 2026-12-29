/** Adds rows through every name that a handler can give a list. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./push-by-name.tsx";

export const names = test("adds a row for each push", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.add, { title: "one" }),
    owner.sends(subject.addRenamed, { title: "two" }),
    owner.sees(subject.titles, ["one", "two"]),
    owner.sends(subject.addTwo, { title: "" }),
    owner.sees(subject.counted, 4),
    owner.sends(subject.addTwo, { title: "three" }),
    owner.sees(subject.titles, [
      "one",
      "two",
      "no title",
      "after ",
      "three",
      "after three",
    ]),
    owner.sees(subject.done, 2),
  ];
});
