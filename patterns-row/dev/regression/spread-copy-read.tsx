/** Reads sorted row copies both locally and in a helper. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Row {
  id: number;
  name: string;
}

type State = { rows: Default<Row[], []> };

function namesOf(rows: readonly Row[]): string {
  return rows.map((row) => row.name).join(",");
}

export default pattern((s: PatternState<State>) => {
  const copy = Array.from(s.rows).toSorted((a, b) => a.id - b.id);
  const first = s.rows.find((r) => r.id === 1);
  return {
    fromLocal: copy.map((r) => r.name).join(","),
    fromHelper: namesOf(Array.from(s.rows).toSorted((a, b) => a.id - b.id)),
    besideLookup: `${first?.id ?? 0}:${namesOf(Array.from(s.rows))}`,
  };
});
