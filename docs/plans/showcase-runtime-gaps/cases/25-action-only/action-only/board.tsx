/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSpace, UI } from "@commonfabric/pattern-language";
interface State { signs: PerSpace<Default<{ name: string }[], []>>; last: PerSpace<Default<string, "none">>; }
const sign = handler<{ from: string }, State>((event, s) => { s.last = event.from; });
export default pattern((s: PatternState<State>) => {
  const press = sign(s);
  return { last: s.last, sign: press, [UI]: (<main><p>last {s.last}</p>{s.signs.map((x) => <p>signed {x.name}.</p>)}</main>) };
});
