/** A counter that also shows which edition of the pattern is installed. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  count: Default<number, 0>;
}

const raise = handler<void, State>((_, s) => {
  s.count += 1;
});

export default pattern((s: PatternState<State>) => ({
  count: s.count,
  edition: "first",
  raise: raise(s),
  [TITLE]: "Counter",
  [UI]: (
    <button type="button" onClick={raise(s)}>
      Raised {s.count} times
    </button>
  ),
}));
