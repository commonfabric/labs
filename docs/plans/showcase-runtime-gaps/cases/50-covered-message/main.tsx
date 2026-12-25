/** @jsxImportSource @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { n: Default<number, 0> };

const refuse = handler<void, State>((_, s) => {
  if (s.n >= 0) throw new Error("Not today");
});

/** The square covers the message that its own press leads to. */
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <button
      type="button"
      onClick={refuse(s)}
      style="position:absolute;left:0;top:0;width:3000px;height:3000px;z-index:1;background-color:#ee6a12"
    >
      Press
    </button>
  ),
}));
