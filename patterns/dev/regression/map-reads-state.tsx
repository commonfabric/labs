// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Exports lists whose callbacks read state beside their own row. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Row {
  name: string;
  group: string;
  rank: number;
}

type State = { rows: Default<Row[], []>; limit: Default<number, 2> };

const setLimit = handler<{ limit: number }, State>(({ limit }, s) => {
  s.limit = limit;
});

export default pattern((s: PatternState<State>) => {
  return {
    counts: s.rows.map((r) =>
      String(s.rows.filter((o) => o.group === r.group).length)
    ),
    marked: s.rows.map((r) => r.name + String(s.limit)),
    markedAbove: s.rows.filter((r) => r.rank >= s.limit)
      .map((r) => r.name + String(s.limit)),
    below: s.rows.filter((r) => r.rank < s.limit).length,
    any: s.rows.some((r) => r.rank < s.limit),
    all: s.rows.every((r) => r.rank < s.limit),
    setLimit: setLimit(s),
  };
});
