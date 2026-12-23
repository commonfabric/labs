/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, type PerSpace, type PerUser, TITLE, UI } from "@commonfabric/pattern-language";
interface State { now: PerSpace<Default<number, 0>>; voice: PerUser<Default<number, 0>>; }
const prepare = handler<{ conductor: string }, Pick<State, "now">>(({ conductor }, s) => { s.now = conductor.length; });
export default pattern((s: PatternState<State>) => ({
  now: s.now,
  prepare: prepare(s),
  [TITLE]: "Last Tram",
  [UI]: (<main><h1>Last Tram</h1><p>The next rehearsal {s.now}</p></main>),
}));
