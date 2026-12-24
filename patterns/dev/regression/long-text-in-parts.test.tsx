/** Searches a text that is too long for one event, one part in each event. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./long-text-in-parts.tsx";

/** 300,000 characters have 30 whole lines of 9,972 characters. */
export const long = test("reads a long text in several events", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.fill, { size: 300_000 }),
    owner.sees(subject.from, 300_000),
    owner.sees(subject.count, 30),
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
