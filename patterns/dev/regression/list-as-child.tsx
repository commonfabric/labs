// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Shows lists of texts and numbers as children of an element. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  tags: Default<string[], []>;
  more?: (string | number)[];
  rows: Default<{ name: string }[], []>;
};

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <h1>{s.tags}</h1>
      <h2>{s.more}</h2>
      <h3>{s.rows.map((row) => `${row.name};`)}</h3>
      <h4>{s.tags.map((tag) => [tag, "!"])}</h4>
    </main>
  ),
}));
