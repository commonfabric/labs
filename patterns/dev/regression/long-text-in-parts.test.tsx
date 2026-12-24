/** Searches the longest text that a field can hold, one part in each event. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./long-text-in-parts.tsx";

/** 1,048,576 characters have 105 whole lines of 9,972 characters. */
export const longest = test("reads the longest text in several events", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.fill, { size: 1_048_576 }),
    owner.sees(subject.from, 1_048_576),
    owner.sees(subject.count, 105),
    owner.sees(subject.problem, ""),
  ];
});

/** A second text is read from its start. */
export const again = test("reads a second text", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.load, { text: "https://example.org/a and" }),
    owner.sees(subject.count, 1),
    owner.sends(subject.load, { text: "https://example.org/b" }),
    owner.sees(subject.count, 2),
    owner.sees(subject.from, 21),
  ];
});
