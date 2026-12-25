/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { handler, pattern, type Default, type PatternState, type PerSession, type PerUser, TITLE, UI, type Verb } from "@commonfabric/pattern-language";
interface Row { name: string; n: number }
interface S { rows: Default<Row[], []>; at: PerSession<Default<number, 0>>; }
const go = handler<{ to: number }, Pick<S, "at">>(({ to }, s) => { s.at = to; });
const fill = handler<void, Pick<S, "rows">>((_, s) => { for (const one of [{ name: "Ada", n: 1 }, { name: "Bob", n: 2 }]) s.rows.push(one); });
const One = pattern((s: PatternState<{ name: string; n: number; at: number }>) => ({ [UI]: (<span>{s.name}{s.n === s.at ? " chosen" : ""}</span>) }));
const Keys = pattern((s: PatternState<{ pick: Verb<{ to: number }> }>) => ({ [UI]: (<div><button type="button" onClick={() => s.pick({ to: 1 })}>One</button><button type="button" onClick={() => s.pick({ to: 2 })}>Two</button></div>) }));
export default pattern((s: PatternState<S>) => ({ fill: fill(s), [UI]: (<div><p>This page tries how fast a press on a button shows a text that depends on it.</p><ul>{s.rows.map((r) => <li><One name={r.name} n={r.n} at={s.at} /></li>)}</ul><Keys pick={go(s)} /><button type="button" onClick={fill(s)}>Fill</button></div>) }));
