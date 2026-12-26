/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Names the winters and weeks along the edges of the chart. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { FIRST, shortDay, winterName } from "./calendar.ts";
import {
  monthStyle,
  nearWinterStyle,
  weekTagStyle,
  winterTagStyle,
} from "./chart.ts";

/** The part of the chart in view. */
interface AxesInput {
  closer: boolean;
  start: number;
  week: number;
  /** The last winter in the book. */
  last: number;
}

/** Months over all winters, or nearby winters beside the close view. */
export const Axes = pattern((s: PatternState<AxesInput>) => ({
  [UI]: (
    <div>
      {!s.closer &&
        [
          "0Jul",
          "31Aug",
          "62Sep",
          "92Oct",
          "123Nov",
          "153Dec",
          "184Jan",
          "215Feb",
          "243Mar",
          "274Apr",
          "304May",
          "335Jun",
        ].map((month) => (
          <span style={monthStyle(Number(month.slice(0, -3)))}>
            {month.slice(-3)}
          </span>
        ))}
      {s.closer &&
        [-10, -8, -6, -4, -2, 2, 4, 6, 8, 10].map((offset) => (
          <span style={nearWinterStyle(offset)}>
            {s.start + offset >= FIRST &&
                s.start + offset <= s.last
              ? `${s.start + offset}`
              : ""}
          </span>
        ))}
      <span style={winterTagStyle(s.closer, s.start)}>
        {winterName(s.start).slice(2)}
      </span>
      <span style={weekTagStyle(s.closer, s.week)}>
        {shortDay(s.week)}
      </span>
    </div>
  ),
}));
