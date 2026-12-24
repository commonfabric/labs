// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Default values in the parameters of handlers, helpers and row callbacks. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
  size?: number;
}

interface State {
  items: Default<Item[], []>;
  tens: Default<number, 0>;
}

function name(title: string, size = 10, unit?: string): string {
  return title + " " + size + (unit ?? "");
}

interface Added {
  title: string;
  size?: number;
  times?: number;
}

const add = handler<Added, State>(({ title, size, times = 1 }, { items }) => {
  for (let i = 0; i < times; i++) items.push({ title, size });
});

const count = handler<void, State>((_, s) => {
  s.tens = s.items.filter(({ size = 10 }) => size === 10).length;
});

/** A size that is left out counts as ten everywhere. */
export default pattern((s: PatternState<State>) => ({
  [TITLE]: "Sizes",
  names: s.items.map(({ title, size }) => name(title, size)).join(", "),
  units: s.items.map(({ title }) => name(title, undefined, "kg")).join(", "),
  lines: s.items.map(({ title, size = 10 }) => title + ": " + size),
  shown: s.items.filter(({ size = 10 }) => size === 10).length,
  tens: s.tens,
  add: add(s),
  count: count(s),
  [UI]: (
    <ul>
      {s.items.map(({ title, size = 10 }) => <li>{title}: {size}</li>)}
    </ul>
  ),
}));
