/** Checks direct and copied lengths of a list and its filtered view. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./proxy-length-repro.tsx";

/** A single append changes both lists and preserves the label width. */
export const lengths = test("measures the original list and a copy", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ items: [] });
  return [
    owner.sees(subject.items, (rows) => rows.length === 0),
    owner.sees(subject.filteredItems, (rows) => rows.length === 0),
    owner.sees(subject.label, "Total: 0"),
    owner.sees(subject.labelLength, 8),
    owner.sees(subject.itemCount, 0),
    owner.sees(subject.copyLength, 0),
    owner.sees(subject.filteredLength, 0),
    owner.sees(subject.filteredCopyLength, 0),
    owner.sends(subject.addItem, {}),
    owner.sees(subject.items, (rows) => rows.length === 1),
    owner.sees(subject.filteredItems, (rows) => rows.length === 1),
    owner.sees(subject.label, "Total: 1"),
    owner.sees(subject.labelLength, 8),
    owner.sees(subject.itemCount, 1),
    owner.sees(subject.copyLength, 1),
    owner.sees(subject.filteredLength, 1),
    owner.sees(subject.filteredCopyLength, 1),
  ];
});
