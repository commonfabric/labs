/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { type Default, pattern, type PatternState, UI } from "@commonfabric/pattern-language";

type State = { n: Default<number, 0> };
export default pattern((s: PatternState<State>) => ({
  ok: s.n === 0,
  [UI]: (
    <div>{s.n}<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#10163a" fill-opacity="0.3" /></svg></div>
  ),
}));
