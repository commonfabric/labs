/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, once, pattern, type PatternState, type PerSpace, type PerUser, UI } from "@commonfabric/pattern-language";
interface State { visits: PerSpace<Default<{ text: string }[], []>>; mine: PerUser<Default<string, "not greeted">>; }
const greet = handler<{ text: string }, State>(({ text }, s) => { s.visits.push({ text }); s.mine = text; });
export default pattern((s: PatternState<State>) => { const send = greet(s); const first = once<PerUser<boolean>>(send, { text: "hello" }); return { send, [UI]: (<main><p>mine {s.mine}, visits {s.visits.length}, waiting {first.pending ? "yes" : "no"}</p></main>) }; });
