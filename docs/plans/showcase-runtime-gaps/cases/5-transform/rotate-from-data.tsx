import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
type State = { turns: Default<number, 0> };
const turn = handler<void, State>((_, s) => {
  s.turns = s.turns + 1;
});
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <button type="button" onClick={turn(s)}>
      <div
        style={`transform:rotate(${s.turns * 45}deg);transition:transform 0.6s`}
      >
        handle
      </div>
    </button>
  ),
}));
