/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The round to knit as a strip of large squares, with the round numbers. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { ROUNDS } from "./chart.ts";
import { pickFrame, repeatFrame, rowLabel, square } from "./layout.ts";

/** What the strip shows. It holds no controls. */
interface StripInput {
  /** The round to knit. */
  round: number;
  /** Stitches in the round. */
  size: number;
  /** The number of the rightmost stitch, counted from the start of the round. */
  first: number;
  /** The yarns of twenty-five stitches, from the right edge to the left. */
  yarns: string;
  /** The count to print on each square, or a space. */
  counts: string;
  /** Stitches in the repeat to frame. */
  span: number;
  /** The picked stitches by number. Both are zero when none is picked. */
  pickedFirst: number;
  pickedLast: number;
}

/** Lies over the drawn rounds. A narrow screen shows the middle. */
export const Strip = pattern((s: PatternState<StripInput>) => ({
  [UI]: (
    <div>
      <div style="position: absolute; top: 0; bottom: 0; left: 0; right: 31px; display: flex; justify-content: center; overflow: hidden">
        <div style="position: relative; flex: none; width: 600px; height: 220px">
          <div style={repeatFrame(s.span)} />
          <div style="position: absolute; left: 0; bottom: 87px; display: flex; flex-direction: row-reverse; box-shadow: 0 0 0 3px #16283d">
            {[
              0,
              1,
              2,
              3,
              4,
              5,
              6,
              7,
              8,
              9,
              10,
              11,
              12,
              13,
              14,
              15,
              16,
              17,
              18,
              19,
              20,
              21,
              22,
              23,
              24,
            ].map((i) => (
              <span
                style={square(
                  s.yarns.slice(i, i + 1),
                  s.first + i >= 1 && s.first + i <= s.size,
                )}
              >
                {s.counts.slice(i, i + 1)}
              </span>
            ))}
            <div
              style={pickFrame(
                s.pickedFirst - s.first,
                s.pickedFirst > 0 ? s.pickedLast - s.pickedFirst + 1 : 0,
              )}
            />
          </div>
        </div>
      </div>
      {[4, 3, 2, 1, 0, -1, -2, -3, -4].map((step) => (
        <span
          style={rowLabel(
            step,
            s.round + step >= 1 && s.round + step <= ROUNDS,
          )}
        >
          {s.round + step}
        </span>
      ))}
    </div>
  ),
}));
