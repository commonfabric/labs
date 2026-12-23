/** @jsxImportSource @commonfabric/pattern-language */
import { isReady, pattern, type PatternState, TITLE, UI, type Wish } from "@commonfabric/pattern-language";
interface State { fruit?: Wish<string, "space", "fruit">; }
export default pattern((s: PatternState<State>) => ({
  [TITLE]: "Wish",
  [UI]: (<main><p>{isReady(s.fruit) ? "The fruit is available" : "No fruit is offered"}</p></main>),
}));
