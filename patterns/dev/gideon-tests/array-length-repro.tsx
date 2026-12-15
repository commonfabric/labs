// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Tracks list length directly and through array callbacks. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  name: string;
}

type State = { items: Default<Item[], []> };

const addItem = handler<{ name: string }, State>(({ name }, s) => {
  s.items.push({ name });
});

export default pattern((s: PatternState<State>) => {
  const count = s.items.length;
  return {
    name: "Array Length Repro",
    items: s.items.map((i) => ({ name: i.name })),
    count,
    filtered: s.items.filter(() => true).length,
    any: s.items.some(() => true),
    label: `length: ${s.items.length}`,
    addItem: addItem(s),
    [UI]: <div role="status">{`Items: ${count}`}</div>,
  };
});
