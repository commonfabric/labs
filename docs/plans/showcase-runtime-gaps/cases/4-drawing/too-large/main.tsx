import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

type State = { times: PerSpace<Default<number, 4000>> };

const more = handler<void, State>((_, s) => {
  s.times = s.times * 2;
});

/** The press saves a number. The view makes the long text from it. */
export default pattern((s: PatternState<State>) => ({
  more: more(s),
  [UI]: (
    <main>
      <p>{s.times} pieces</p>
      <button type="button" onClick={more(s)}>More</button>
      <svg viewBox="0 0 100 100" width="100" height="100" role="img" aria-label="A long line">
        <path d={`M0 0${" L90 90 L0 0".repeat(s.times)}`} stroke="#27476b" fill="none" />
      </svg>
    </main>
  ),
}));
