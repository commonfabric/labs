// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Sorts the distinct values of a stored field with no comparator. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = { rows: Default<{ group: string }[], []> };

export default pattern((s: PatternState<State>) => {
  return {
    sorted: [...new Set(s.rows.map((r) => r.group))].toSorted(),
    first: [...new Set(s.rows.map((r) => r.group))].toSorted().slice(0, 1),
    reversed: [...new Set(s.rows.map((r) => r.group))]
      .toSorted((a, b) => (a < b ? 1 : a > b ? -1 : 0)),
  };
});
