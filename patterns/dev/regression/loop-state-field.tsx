// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Reads and assigns plain state fields inside the loops of a handler. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = {
  rows: Default<{ name: string }[], []>;
  names: Default<string, "">;
  count: Default<number, 0>;
  last: Default<string, "none">;
};

const joinNames = handler<void, State>((_, s) => {
  for (const row of s.rows) {
    if (s.names !== "") s.names = s.names + "+";
    s.names = s.names + row.name;
    s.last = row.name;
  }
});

const countPairs = handler<void, State>((_, s) => {
  s.count = 0;
  for (const left of [1, 2, 3]) {
    for (const right of [1, 2, 3]) {
      if (left < right) s.count = s.count + 1;
    }
  }
});

export default pattern((s: PatternState<State>) => ({
  names: s.names,
  count: s.count,
  last: s.last,
  joinNames: joinNames(s),
  countPairs: countPairs(s),
}));
