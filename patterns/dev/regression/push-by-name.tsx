// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Adds rows to a list that a handler takes from its state by name. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type Item = { title: string; done: Default<boolean, false> };
type State = {
  items: Default<Item[], []>;
  counted: Default<number, 0>;
};

const add = handler<{ title: string }, State>(({ title }, { items }) => {
  items.push({ title });
});

const addRenamed = handler<{ title: string }, State>(
  ({ title }, { items: list }) => {
    list.push({ title });
  },
);

const addTwo = handler<{ title: string }, State>(({ title }, s) => {
  const { items } = s;
  if (title === "") {
    items.push({ title: "no title" });
  } else {
    items.push({ title });
  }
  s.items.push({ title: `after ${title}`, done: true });
  s.counted = items.length;
});

export default pattern((s: PatternState<State>) => ({
  titles: s.items.map((item) => item.title),
  done: s.items.filter((item) => item.done).length,
  counted: s.counted,
  add: add(s),
  addRenamed: addRenamed(s),
  addTwo: addTwo(s),
}));
