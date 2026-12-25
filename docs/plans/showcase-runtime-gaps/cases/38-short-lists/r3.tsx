/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import { handler, pattern, type Default, type PatternState, type PerSession, type PerUser, TITLE, UI, type Verb } from "@commonfabric/pattern-language";
interface Row { name: string; n: number }
interface S { rows: Default<Row[], []>; at: PerSession<Default<number, 0>>; }
const go = handler<{ to: number }, Pick<S, "at">>(({ to }, s) => { s.at = to; });
const fill = handler<void, Pick<S, "rows">>((_, s) => { for (const one of [{ name: "Ada", n: 1 }, { name: "Bob", n: 2 }]) s.rows.push(one); });
export default pattern((s: PatternState<S>) => ({ fill: fill(s), [UI]: (<div><p>This page tries how fast a press on a button shows a text that depends on it. Chosen {s.at === 0 ? "none" : `number ${s.at * 10}`}</p><ul>{s.rows.map((r) => <li aria-current={r.n === s.at ? "true" : "false"}>{r.name}{r.n === s.at ? " chosen" : ""}</li>)}</ul><button type="button" onClick={() => go(s)({ to: 1 })}>One</button><button type="button" onClick={() => go(s)({ to: 2 })}>Two</button><button type="button" onClick={fill(s)}>Fill</button></div>) }));
