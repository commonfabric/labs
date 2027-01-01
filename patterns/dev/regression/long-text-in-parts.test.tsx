/** Searches a text that is too long for one event, one part in each event. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./long-text-in-parts.tsx";

/** Each line has 9,972 characters. */
export const long = test("reads a long text in several events", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.fill, { lines: 30, words: 1_990 }),
    owner.sees(subject.from, 299_160),
    owner.sees(subject.count, 30),
    owner.sees(subject.problem, ""),
  ];
});

/** The link starts at 49,990, and the first part could have 50,000 characters. */
export const whole = test("does not cut a link", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.fill, { lines: 1, words: 9_998 }),
    owner.sees(subject.from, 50_012),
    owner.sees(subject.count, 1),
    owner.sees(subject.first, "https://example.org/a"),
  ];
});

/** Nothing tells where a link in this text would end. */
export const endless = test("says that a word is too long", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sends(subject.solid, { size: 60_000 }),
    owner.sees(subject.from, 0),
    owner.sees(subject.problem, "handler"),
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
