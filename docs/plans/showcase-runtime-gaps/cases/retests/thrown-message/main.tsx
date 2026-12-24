/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface State { left: PerSession<Default<number, 2>>; }
const take = handler<{ loaves: number }, State>(({ loaves }, s) => { if (loaves > s.left) throw new Error("Not enough loaves are left."); s.left = s.left - loaves; });
export default pattern((s: PatternState<State>) => ({ [UI]: (<main><p>left {s.left}</p><button type="button" onClick={() => take(s)({ loaves: 5 })}>Take five</button><button type="button" onClick={() => take(s)({ loaves: 1 })}>Take one</button></main>) }));
