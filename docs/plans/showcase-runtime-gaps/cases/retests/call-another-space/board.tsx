/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/** The board, in a space of its own. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";
interface State {
  count: PerSpace<Default<number, 0>>;
}
const add = handler<{ by: number }, State>(({ by }, s) => {
  s.count += by;
});
export default pattern((s: PatternState<State>) => ({
  total: s.count,
  add: add(s),
  [UI]: <p>Board total {s.count}</p>,
}));
