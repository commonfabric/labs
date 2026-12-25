// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { size: Default<number, 20000000> };

/** The view needs more memory than the server allows. */
export default pattern((s: PatternState<State>) => ({
  [UI]: <p>{`size ${"x".repeat(s.size).length}`}</p>,
}));
