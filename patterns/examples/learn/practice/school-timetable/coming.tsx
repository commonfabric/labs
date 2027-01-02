/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The changes that are still to come. A press on one opens it. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import { dateName, schoolWeek, weekdayName } from "./clock.ts";
import { type Change, changeText } from "./plan.ts";
import { changeStyle, HEADING, MUTED, PART } from "./styles.ts";

interface ComingInput {
  changes: Change[];
  today: number;
  canChange: boolean;
  show: Verb<{ change: Change; weeks: number }>;
}

/** How many weeks the day is after the week that the page shows first. */
function weeksTo(day: number, today: number): number {
  return Math.max(0, (schoolWeek(day) - schoolWeek(today)) / 7);
}

export const Coming = pattern((p: PatternState<ComingInput>) => {
  const coming = p.changes.filter((change) => change.day >= p.today)
    .toSorted((a, b) => a.day - b.day);
  return {
    [UI]: (
      <section aria-label="Coming changes" style={PART}>
        {coming.length > 0 && <h2 style={HEADING}>Coming changes</h2>}
        {coming.slice(0, 8).map((change) => (
          <button
            type="button"
            disabled={!p.canChange}
            style={changeStyle}
            onClick={() =>
              p.show({ change, weeks: weeksTo(change.day, p.today) })}
          >
            <strong>{weekdayName(change.day)}, {dateName(change.day)}</strong>
            <span>{changeText(change)}</span>
          </button>
        ))}
        {coming.length > 8 && (
          <span style={MUTED}>and {coming.length - 8} more later</span>
        )}
      </section>
    ),
  };
});
