/** A pattern that the wall does not know. It stands for anybody's own work. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  title: Default<string, "Shell collection">;
}

export const Shells = pattern((s: PatternState<State>) => ({
  title: s.title,
  [UI]: <p>Three shells from the beach</p>,
}));
