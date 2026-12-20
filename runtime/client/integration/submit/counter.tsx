// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Shares a count through a button whose handler stays outside the public interface. */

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

const increment = handler<void, State>((_, state) => {
  state.count = state.count + 1;
});

/** Displays the space's count to each viewer. */
export const Counter = pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <span>{state.count}</span>
      <button type="button" onClick={increment(state)}>Increment</button>
    </section>
  ),
}));
