/** Tracks list length directly and through array callbacks. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./array-length-repro.tsx";

/** Every read observes the insertion. */
export const lengths = test("reads an empty list and a singleton", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ items: [] });
  return [
    owner.sees(subject.items, []),
    owner.sees(subject.count, 0),
    owner.sees(subject.filtered, 0),
    owner.sees(subject.any, false),
    owner.sees(subject.label, "length: 0"),
    owner.fills(control("status", "Items: 0"), ""),
    owner.sends(subject.addItem, { name: "Test" }),
    owner.sees(subject.items, [{ name: "Test" }]),
    owner.sees(subject.count, 1),
    owner.sees(subject.filtered, 1),
    owner.sees(subject.any, true),
    owner.sees(subject.label, "length: 1"),
    owner.fills(control("status", "Items: 1"), ""),
  ];
});
