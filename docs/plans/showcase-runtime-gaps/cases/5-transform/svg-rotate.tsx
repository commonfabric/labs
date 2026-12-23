import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
type State = { turns: Default<number, 0> };
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <svg viewBox="0 0 100 100">
      <g transform={`rotate(${s.turns * 45} 50 50)`}>
        <rect x="46" y="10" width="8" height="40" />
      </g>
    </svg>
  ),
}));
