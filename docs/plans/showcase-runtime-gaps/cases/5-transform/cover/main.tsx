/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSpace, UI } from "@commonfabric/pattern-language";
interface State { hits: PerSpace<Default<number, 0>>; }
const hit = handler<void, State>((_, s) => { s.hits = s.hits + 1; });
export default pattern((s: PatternState<State>) => ({
  [UI]: (<main><p>hits {s.hits}</p><button type="button" onClick={hit(s)} style="position:absolute;left:-2000px;top:-2000px;width:6000px;height:6000px;z-index:1000;opacity:0.3">cover</button></main>),
}));
