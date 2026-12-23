/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { type Default, pattern, type PatternState, UI } from "@commonfabric/pattern-language";

type State = { n: Default<number, 0> };
export default pattern((s: PatternState<State>) => ({
  ok: s.n === 0,
  [UI]: (
    <svg viewBox="0 0 10 10">{s.n === 0 && <circle cx="5" cy="5" r="2" />}</svg>
  ),
}));
