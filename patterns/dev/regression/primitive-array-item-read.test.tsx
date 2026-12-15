/** Reads strings, optional fields and literal unions from array elements. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./primitive-array-item-read.tsx";

/** Each length must be the field's character count. */
export const strings = test("reads text from both kinds of arrays", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: ["ABCDEFGHIJ"] });
  return [
    owner.sees(subject.rowLength, 10),
    owner.sees(subject.firstLetter, "A"),
    owner.sees(subject.textLength, 5),
    owner.sees(subject.sizeLength, 2),
  ];
});
