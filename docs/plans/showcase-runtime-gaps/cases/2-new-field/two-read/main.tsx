/** @jsxImportSource @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  count: PerSpace<Default<number, 0>>;
  last: PerSpace<Default<number, 0>>;
}

const add = handler<{ by: number }, State>(({ by }, s) => {
  s.count = s.count + by;
  s.last = s.last + by;
});

export default pattern((s: PatternState<State>) => ({
  [TITLE]: "New field",
  count: s.count,
  add: add(s),
  [UI]: <p>{s.count} {s.last}</p>,
}));
