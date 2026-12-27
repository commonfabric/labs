/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The sweaters made from one chart. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Side, Sweater } from "./schemas.ts";
import { ENTRY, ENTRY_TITLE, HEADING, QUIET_BUTTON } from "./styles.ts";

/** The finished sweaters and the one on the needles. */
interface SweatersInput {
  wearer: string;
  sweaters: Sweater[];
  /** Whether the viewer knits the sleeve `side` and can give it up. */
  seated: boolean;
  side: Side;
  leave: Verb<{ side: Side }>;
}

/** Lists the sweater on the needles first, then the finished ones. */
export const Sweaters = pattern((s: PatternState<SweatersInput>) => ({
  [UI]: (
    <section>
      <h2 style={HEADING}>Sweaters from this chart</h2>
      <article style={ENTRY}>
        <h3 style={ENTRY_TITLE}>{s.wearer}, on the needles</h3>
        {s.seated && (
          <button
            type="button"
            style={QUIET_BUTTON}
            onClick={() => s.leave({ side: s.side })}
          >
            Give up my sleeve
          </button>
        )}
      </article>
      {s.sweaters.toSorted((a, b) => b.year - a.year).map((sweater) => (
        <article style={ENTRY}>
          <h3 style={ENTRY_TITLE}>{sweater.wearer}, {sweater.year}</h3>
          <p style="margin: 4px 0 0; color: #44586b">{sweater.story}</p>
        </article>
      ))}
    </section>
  ),
}));
