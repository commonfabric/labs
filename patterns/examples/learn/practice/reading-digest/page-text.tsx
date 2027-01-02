/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The text of a page, divided where the part for the model ends. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { strangeStyle } from "./styles.ts";

interface State {
  given: string;
  rest: string;
  asked: boolean;
}

export const PageText = pattern((s: PatternState<State>) => ({
  [UI]: (
    <div style="display:grid;gap:0.75rem">
      <strong>
        {s.asked
          ? "The model got this part of the page"
          : "The model gets this part if you ask for a summary"}
      </strong>
      <div
        role="region"
        aria-label="Text from the page"
        style={strangeStyle}
      >
        {s.given}
      </div>
      {s.rest !== "" && (
        <div style="display:grid;gap:0.75rem">
          <strong>The model does not get the rest</strong>
          <div
            role="region"
            aria-label="Rest of the page"
            style={strangeStyle}
          >
            {s.rest}
          </div>
        </div>
      )}
    </div>
  ),
}));
