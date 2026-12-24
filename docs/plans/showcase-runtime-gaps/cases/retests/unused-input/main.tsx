/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Line {
  text: string;
}
type State = {
  /** Nothing reads it. */
  bakers: Default<Principal[], []>;
  log: PerSpace<Default<Line[], []>>;
  count: PerSession<Default<number, 0>>;
};
/** Changes only the tab, so the browser runs it. */
const more = handler<void, State>((_, s) => {
  s.count = s.count + 1;
});
/** Changes the shared list and the tab, so the server runs it. */
const both = handler<void, State>((_, s) => {
  s.log.push({ text: `count was ${s.count}` });
  s.count = s.count + 1;
});
export default pattern((s: PatternState<State>) => ({
  log: s.log,
  [TITLE]: "Mixed event",
  [UI]: (
    <main>
      <p>direct {s.count}, computed {`${s.count + 0}`}</p>
      <button onClick={more(s)}>More</button>
      <button onClick={both(s)}>Both</button>
      {s.log.map((line) => <p>{line.text}</p>)}
    </main>
  ),
}));
