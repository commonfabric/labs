// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Reads the same writable list in a helper, a child and a handler. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

type State = { rows: Default<string[], []>; recorded: Default<number, 0> };

function sizeOf(rows: readonly string[]): number {
  return rows.length;
}

const Size = pattern((s: PatternState<{ rows: string[] }>) => ({
  size: sizeOf(s.rows),
}));

const add = handler<{ row: string }, State>(({ row }, s) => {
  if (sizeOf(s.rows) < 3) s.rows = s.rows.concat([row]);
});

const record = handler<Click, State>((_, s) => {
  s.recorded = sizeOf(s.rows);
});

export default pattern((s: PatternState<State>) => {
  const child = Size({ rows: s.rows });
  return {
    fromHelper: sizeOf(s.rows),
    fromPattern: child.size,
    add: add(s),
    record: record(s),
    recorded: s.recorded,
    rows: s.rows,
  };
});
