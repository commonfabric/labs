import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { total: Default<number, 0> };

const add = handler<{ by: number }, State>(({ by }, s) => {
  s.total += by;
});

/** The other instance. `page.tsx` shows its total and calls its verb. */
export default pattern((s: PatternState<State>) => ({
  total: s.total,
  add: add(s),
  [UI]: <p>Total: {s.total}</p>,
}));
