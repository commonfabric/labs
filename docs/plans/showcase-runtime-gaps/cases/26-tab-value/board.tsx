/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  free: Default<boolean, false>;

  /** The booking this tab is moving. */
  held?: PerSession<number>;
}

const finish = handler<{ machine: number }, State>((_, s) => {
  s.free = true;
  s.held = undefined;
});

export default pattern((s: PatternState<State>) => ({
  free: s.free,
  finish: finish(s),
  [UI]: <p>{s.free ? "free" : "in use"}</p>,
}));
