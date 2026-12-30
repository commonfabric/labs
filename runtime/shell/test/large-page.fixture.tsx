// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { size: Default<number, 3> };

const grow = handler<void, State>((_, s) => {
  s.size = 20_000_000;
});

const shrink = handler<void, State>((_, s) => {
  s.size = 4;
});

/** The view makes a text whose length is a stored number. */
export default pattern((s: PatternState<State>) => ({
  grow: grow(s),
  shrink: shrink(s),
  [UI]: <p>{`size ${"x".repeat(s.size).length}`}</p>,
}));
