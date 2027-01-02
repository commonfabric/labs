/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The state of the page with a handler that makes many readings at once. */

import {
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
import { save, type State, typeNumber } from "./actions.ts";

/** One reading a day until yesterday, with 1 kWh a day. */
const fill = handler<{ count: number }, State>(({ count }, s, { utcDay }) => {
  for (let i = count; i > 0; i--) {
    s.readings.push({
      kind: "Electricity",
      day: utcDay - i,
      value: 1000 * (600 - i),
    });
  }
});

export const Full = pattern((s: PatternState<State>) => ({
  count: s.readings.length,
  fill: fill(s),
  typeNumber: typeNumber(s),
  save: save(s),
}));

export default Full;
