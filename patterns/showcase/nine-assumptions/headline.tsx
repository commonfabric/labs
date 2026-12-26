/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What the till says about the forecast, in one line. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { SIGN_LETTERS } from "./styles.ts";

/** For example "Three". */
function numberWord(count: number): string {
  if (count === 1) return "One";
  if (count === 2) return "Two";
  if (count === 3) return "Three";
  if (count === 4) return "Four";
  return `${count}`;
}

interface Props {
  /** How many full weeks the till covers. */
  weeks: number;
  /** How many weeks in a row, up to now, were below the forecast. */
  below: number;
}

export const Headline = pattern(({ weeks, below }: PatternState<Props>) => ({
  [UI]: (
    <h1
      style={`${SIGN_LETTERS};margin:22px 0 4px;font-size:46px;line-height:48px`}
    >
      {weeks === 0
        ? "The till has nothing to say yet."
        : below === 0
        ? "The till and the forecast agree."
        : below === 1
        ? "Last week was below the forecast."
        : `${numberWord(below)} weeks below the forecast.`}
    </h1>
  ),
}));
