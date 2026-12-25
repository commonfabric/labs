// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Handlers and functions whose body is one call or one assignment. A handler
 * that returns such a call does not run the statements after it.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  open: Default<boolean, false>;
  count: Default<number, 0>;
};

const clear = (s: PatternState<State>) => {
  s.count = 0;
  s.open = false;
};
const step = (s: PatternState<State>, by: number) => s.count += by;

const open = handler<void, State>((_, s) => s.open = true);
const reset = handler<void, State>((_, s) => clear(s));
const add = handler<{ by: number }, State>(({ by }, s) => {
  if (by < 0) return clear(s);
  step(s, by);
});

export default pattern((s: PatternState<State>) => ({
  open: s.open,
  count: s.count,
  show: open(s),
  reset: reset(s),
  add: add(s),
  [UI]: <p>{s.count}</p>,
}));
