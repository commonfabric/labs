/** Runs handlers and functions whose body is one call or one assignment. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./short-bodies.tsx";

export const results = test("runs a body of one expression", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.show, undefined),
    owner.sees(subject.open, true),
    owner.sends(subject.add, { by: 3 }),
    owner.sends(subject.add, { by: 2 }),
    owner.sees(subject.count, 5),
    owner.sends(subject.add, { by: -1 }),
    owner.sees(subject.count, 0),
    owner.sees(subject.open, false),
    owner.sends(subject.show, undefined),
    owner.sends(subject.reset, undefined),
    owner.sees(subject.open, false),
  ];
});
