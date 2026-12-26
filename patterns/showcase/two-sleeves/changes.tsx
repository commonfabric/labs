/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Every place where the sweater differs from its chart. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { onBoth } from "./knitting.ts";
import type { Side, Slip } from "./schemas.ts";
import { ENTRY, ENTRY_TITLE, HEADING, QUIET_BUTTON } from "./styles.ts";
import { outcome, whatChanged } from "./wording.ts";

/** The marked changes, and what the viewer can do with them. */
interface ChangesInput {
  slips: Slip[];
  /** Whether the viewer knits the sleeve `side`. */
  seated: boolean;
  side: Side;
  /** The rounds finished on the other sleeve. */
  across: number;
  look: Verb<{ round: number }>;
  removeSlip: Verb<{ slip: Slip }>;
}

/** Lists the changes from the top of the sleeve down. */
export const Changes = pattern((s: PatternState<ChangesInput>) => ({
  [UI]: (
    <section>
      <h2 style={HEADING}>Where this sweater differs from the chart</h2>
      {s.slips.toSorted((a, b) => b.round - a.round).map((slip) => (
        <article style={ENTRY}>
          <h3 style={ENTRY_TITLE}>
            Round {slip.round}: {whatChanged(slip.yarns, slip.charted)}
          </h3>
          {slip.story !== "" && (
            <p style="margin: 4px 0 0">{slip.by}: “{slip.story}”</p>
          )}
          <p style="margin: 4px 0 0; color: #44586b">{outcome(slip)}</p>
          <button
            type="button"
            style={QUIET_BUTTON}
            onClick={() =>
              s.look({ round: slip.round })}
          >
            See round {slip.round}
          </button>
          {s.seated && slip.side === s.side && !onBoth(slip, s.across) && (
            <button
              type="button"
              style={QUIET_BUTTON}
              onClick={() => s.removeSlip({ slip })}
            >
              Remove this mark
            </button>
          )}
        </article>
      ))}
    </section>
  ),
}));
