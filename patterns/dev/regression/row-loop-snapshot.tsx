// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Changes the membership of a stored collection inside and after a loop. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = {
  rows: Default<{ name: string }[], []>;
  log: Default<{ name: string }[], []>;
};

const copyEach = handler<void, State>((_, s) => {
  for (const row of s.rows) {
    s.rows.push({ name: row.name + "2" });
    s.log.push({ name: row.name });
  }
});

const removeNamed = handler<{ name: string }, State>(
  ({ name }, s) => {
    const row = s.rows.find((candidate) => candidate.name === name);
    if (row === undefined) return;
    const removed = row.name;
    s.rows.remove(row);
    s.log.push({ name: removed });
  },
);

export default pattern((s: PatternState<State>) => ({
  names: s.rows.map((row) => row.name),
  log: s.log.map((entry) => entry.name),
  copyEach: copyEach(s),
  removeNamed: removeNamed(s),
}));
