/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Fills the list of meals quickly, to test that it stops growing. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { join } from "../../join.tsx";
import { feed, type State } from "./actions.ts";

const fill = handler<{ count: number }, State>(
  ({ count }, s, { issuer, time }) => {
    for (let i = count; i > 0; i--) {
      s.feedings.push({ by: issuer, at: time - i * 43200 });
    }
  },
);

export const Full = pattern((s: PatternState<State>) => ({
  ages: s.feedings.map((f) => f.at),
  join: join(s),
  feed: feed(s),
  fill: fill(s),
  [UI]: <p>{s.feedings.length} meals</p>,
}));
