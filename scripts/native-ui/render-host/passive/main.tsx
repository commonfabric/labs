import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";
type State = { message: PerSpace<Default<string, "Welcome aboard">> };
export default pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <h1>Bulletin</h1>
      <p>{state.message}</p>
    </section>
  ),
}));
