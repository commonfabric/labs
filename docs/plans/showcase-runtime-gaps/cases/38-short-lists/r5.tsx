/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { handler, pattern, type Default, type PatternState, type PerSession, type PerUser, TITLE, UI, type Verb } from "@commonfabric/pattern-language";
interface S { at: PerSession<Default<number, 0>>; }
const go = handler<{ to: number }, Pick<S, "at">>(({ to }, s) => { s.at = to; });
const Keys = pattern((s: PatternState<{ pick: Verb<{ to: number }> }>) => ({ [UI]: (<div><button type="button" onClick={() => s.pick({ to: 1 })}>One</button><button type="button" onClick={() => s.pick({ to: 2 })}>Two</button></div>) }));
export default pattern((s: PatternState<S>) => { const pick = go(s); return { [UI]: (<div><p>This page tries how fast a press on a button shows a text that depends on it. Chosen {s.at === 0 ? "none" : `number ${s.at * 10}`}</p><Keys pick={pick} /></div>) }; });
