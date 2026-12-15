/** Exercises the same budget setter while a separate holder retains its row. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";

import { type Budget, type Forms, setBudget } from "./forms.ts";

interface Selection {
  budget: Budget;
}

type Input = Forms & { selection: PerSession<Default<Selection[], []>> };

const hold = handler<void, Input>((_, s) => {
  for (const row of s.selection.slice()) s.selection.remove(row);
  const budget = s.budgets.at(0);
  if (budget !== undefined) s.selection.push({ budget });
});

const remove = handler<void, Input>((_, s) => {
  for (const row of s.selection.slice()) {
    if (s.budgets.includes(row.budget)) s.budgets.remove(row.budget);
    s.selection.remove(row);
  }
});

/** Reads and removes a previously selected budget through its reference. */
export default pattern((s: PatternState<Input>) => {
  const held = s.selection.at(0);
  return {
    setBudget: setBudget(s),
    hold: hold(s),
    remove: remove(s),
    matches: held !== undefined && held.budget === s.budgets.at(0),
    limit: held === undefined ? undefined : held.budget.limit,
    limits: s.budgets.map((b) => b.limit),
  };
});
