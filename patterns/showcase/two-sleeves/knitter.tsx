/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The heading above one sleeve. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { ROUNDS } from "./chart.ts";
import type { Side } from "./schemas.ts";
import { KNITTER } from "./styles.ts";

/** Who knits the sleeve and how far it has come. */
interface KnitterInput {
  side: Side;
  /** The name from the knitter's profile, or empty for a free sleeve. */
  name: string;
  /** Whether the viewer is this knitter. */
  own: boolean;
  /** The example knitter who began the sleeve, or empty. */
  example: string;
  done: number;
}

/**
 * Shows the knitter with initials. A page cannot show a picture that is stored
 * in another space, and a profile keeps its picture in its own.
 */
export const Knitter = pattern((s: PatternState<KnitterInput>) => ({
  [UI]: (
    <div style="flex: 1 1 0; min-width: 0; text-align: center">
      {s.name !== "" && <cf-avatar name={s.name} />}
      <h2 style={KNITTER}>
        {s.name === "" ? `The ${s.side} sleeve is free` : s.name}
        {s.own ? " (you)" : ""}
      </h2>
      <p style="margin: 2px 0 0; font-size: 14px; line-height: 1.35; color: #44586b">
        {s.example !== "" && (
          <span>
            begun by {s.example} (example)
            <br />
          </span>
        )}
        {s.done === ROUNDS ? "finished" : `${s.done} of ${ROUNDS} rounds`}
      </p>
    </div>
  ),
}));
