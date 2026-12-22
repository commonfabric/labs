/** Reads and assigns plain state fields inside the loops of a handler. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./loop-state-field.tsx";

export const joined = test("each step sees the previous assignment", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: [{ name: "a" }, { name: "b" }] });
  return [
    owner.sends(subject.joinNames, undefined),
    owner.sees(subject.names, "a+b"),
    owner.sees(subject.last, "b"),
  ];
});

export const empty = test("a loop with no steps assigns nothing", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: [] });
  return [
    owner.sends(subject.joinNames, undefined),
    owner.sees(subject.names, ""),
    owner.sees(subject.last, "none"),
  ];
});

export const nested = test("a nested loop assigns the same field", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: [] });
  return [
    owner.sends(subject.countPairs, undefined),
    owner.sees(subject.count, 3),
  ];
});
