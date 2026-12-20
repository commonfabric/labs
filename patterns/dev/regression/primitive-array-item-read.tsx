// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Reads strings, optional fields and literal unions from array elements. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

interface Label {
  text?: string;
  size: "s" | "md";
}

type State = { rows: string[] };

export default pattern((s: PatternState<State>) => {
  const labels: Label[] = [{ text: "Hello", size: "md" }];
  const row = s.rows.at(0) ?? "";
  const label = labels.at(0);
  return {
    rowLength: row.length,
    firstLetter: row.slice(0, 1),
    textLength: label === undefined ? 0 : (label.text ?? "").length,
    sizeLength: label === undefined ? 0 : `${label.size}`.length,
  };
});
