/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The question that follows a tap on a stitch. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Side, Sleeve } from "./schemas.ts";
import { BUTTON, QUIET_BUTTON } from "./styles.ts";
import { whichStitches } from "./wording.ts";

/** The stitches that the viewer picked in one round. */
interface PickedInput {
  round: number;
  first: number;
  last: number;
  /** The yarns that were used and the ones that the chart asks for. */
  used: string;
  /** The viewer's own sleeve. */
  side: Side;
  sleeves: Sleeve[];
  mark: Verb<{ round: number; first: number; last: number; story: string }>;
  pick: Verb<{ stitch: number }>;
}

/** Marks the picked stitches or lets them go. */
export const Picked = pattern((s: PatternState<PickedInput>) => {
  const partner = s.sleeves.find((row) => row.side !== s.side)?.knitter ?? "";
  return {
    [UI]: (
      <div style="margin: 16px 0 0; padding: 14px; border-radius: 14px; background-color: #fdf1d3">
        <h3 style="margin: 0 0 4px; font-size: 18px; font-weight: 700">
          Wrong color on {whichStitches(s.first, s.last)}?
        </h3>
        <p style="margin: 0 0 10px; font-size: 15px">
          You knit {s.used}. Tap another stitch to mark all between.
        </p>
        <div style="display: flex; flex-wrap: wrap; gap: 10px 20px">
          <button
            type="button"
            style={BUTTON}
            onClick={() =>
              s.mark({
                round: s.round,
                first: s.first,
                last: s.last,
                story: "",
              })}
          >
            {partner === "" ? "Mark it" : `Mark it for ${partner}`}
          </button>
          <button
            type="button"
            style={QUIET_BUTTON}
            onClick={() => s.pick({ stitch: 0 })}
          >
            Never mind
          </button>
        </div>
      </div>
    ),
  };
});
