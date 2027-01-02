/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What comes out of a bottle when somebody pulls the cork. */

import {
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { letter, quiet } from "./styles.ts";

/** What the shore uses of a bottle. */
export type BottleRef = InstanceRef<
  {
    text: string;
    corked: boolean;
    cork: Verb<{ text: string }>;
    uncork: Verb<void>;
  }
>;

const Letter = pattern((s: PatternState<{ bottle: BottleRef }>) => ({
  [UI]: (
    <div style="min-width:0">
      {isUnavailable(s.bottle.text)
        ? (
          <p role="note" aria-label="Cork" style={quiet}>
            The cork does not move.
          </p>
        )
        : s.bottle.text === ""
        ? (
          <p role="note" aria-label="Cork" style={quiet}>
            The bottle is empty.
          </p>
        )
        : (
          <p role="note" aria-label="Letter" style={letter}>
            {s.bottle.text}
          </p>
        )}
    </div>
  ),
}));

export default Letter;
