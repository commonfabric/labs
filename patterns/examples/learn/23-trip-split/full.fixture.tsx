/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Fills the list of expenses quickly, to test what happens at its end. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { join } from "../people.ts";
import { add, type State } from "./actions.ts";

const fill = handler<{ count: number }, State>(({ count }, s) => {
  for (let i = 0; i < count; i++) {
    s.expenses.push({ title: "Lunch", icon: "🥪", cents: 100 });
  }
});

export const Full = pattern((s: PatternState<State>) => ({
  count: s.expenses.length,
  join: join(s),
  add: add(s),
  fill: fill(s),
  [UI]: <p>{s.expenses.length} expenses</p>,
}));
