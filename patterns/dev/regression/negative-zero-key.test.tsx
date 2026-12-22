/** Keeps a negative zero as zero in a `Set` element and a `Map` key. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./negative-zero-key.tsx";

export const keys = test("normalizes only the key", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sees(subject.fromList, [true]),
    owner.sees(subject.added, [true]),
    owner.sees(subject.mapped, [true, false]),
    owner.sees(subject.untouched, [false]),
  ];
});
