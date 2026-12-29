/** The spoon in the door of oven 2, which the bakers keep to themselves. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { SHEET } from "../look.ts";

/**
 * A sheet of the drawing that `main.tsx` shows only to bakers. It is absent from
 * other pages, but it is part of the source, which everyone may read. Real
 * secrets belong in stored rows.
 */
// deno-lint-ignore ban-types -- The drawing takes no input.
export const Spoon = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div
      role="img"
      aria-label="A wooden spoon holds the door of oven 2 shut."
      style={SHEET}
    >
      <svg viewBox="0 0 2200 1000" width="100%" height="100%">
        <path
          d="M812 486L826 632"
          stroke="#6b452e"
          stroke-width="17"
          stroke-linecap="round"
        />
        <path
          d="M812 486L826 632"
          stroke="#d9a466"
          stroke-width="11"
          stroke-linecap="round"
        />
        <path
          d="M796 470Q794 440 811 438Q828 440 828 468Q826 492 814 494Q800 492 796 470Z"
          fill="#d9a466"
          stroke="#6b452e"
          stroke-width="4"
        />
      </svg>
    </div>
  ),
}));
