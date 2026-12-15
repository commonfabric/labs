// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Tests the truthiness and value of badge fields through row references. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Row {
  title: string;
  badge: string;
}

type State = { rows: Default<Row[], []> };

function hasBadge(badge: string): string {
  return badge ? "yes" : "no";
}

export default pattern((s: PatternState<State>) => {
  const shown = s.rows.slice(0);
  return {
    hasBadge: shown.map((row) => hasBadge(row.badge)),
    badges: shown.map((row) => row.badge),
  };
});
