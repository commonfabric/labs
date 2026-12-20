// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Checks direct and copied lengths of a list and its filtered view. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

interface Item {
  name: string;
}

type State = { items: Default<Item[], []> };

const addItem = handler<Click, State>((_, s) => {
  s.items.push({ name: `Item ${s.items.length + 1}` });
});

export default pattern((s: PatternState<State>) => {
  const items = s.items.map((row) => ({ name: row.name }));
  const filteredItems = s.items.filter((i) => i.name !== "").map((row) => ({
    name: row.name,
  }));
  const label = `Total: ${s.items.length}`;
  return {
    name: "Proxy Length Repro",
    items,
    filteredItems,
    label,
    labelLength: label.length,
    itemCount: s.items.length,
    copyLength: Array.from(items).length,
    filteredLength: filteredItems.length,
    filteredCopyLength: Array.from(filteredItems).length,
    addItem: addItem(s),
  };
});
