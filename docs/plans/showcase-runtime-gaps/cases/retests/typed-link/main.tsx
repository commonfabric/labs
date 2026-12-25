/** @jsxImportSource @commonfabric/pattern-language */
import { type Default, handler, pattern, type PatternState, type PerSession, UI } from "@commonfabric/pattern-language";
interface Row { url: string }
interface State { a: Default<Row[], []>; b: Default<Row[], []>; c: Default<string, "">; d: Default<Row[], []>; e: Default<string, ""> }
const rowMessage = handler<{ message: string }, State>(({ message }, s) => { s.a.push({ url: message }); });
const rowMessageDot = handler<{ message: string }, State>((e, s) => { s.b.push({ url: e.message }); });
const fieldChange = handler<{ value: string }, State>((e, s) => { s.c = e.value; });
const rowSubmit = handler<{ value: string }, State>((e, s) => { s.d.push({ url: e.value }); });
const fieldNative = handler<{ value: string }, State>((e, s) => { s.e = e.value; });
export default pattern((s: PatternState<State>) => ({
  [UI]: (<main>
    <cf-message-input aria-label="One" buttonText="Go" oncf-send={rowMessage(s)} />
    <cf-message-input aria-label="Two" buttonText="Go" oncf-send={rowMessageDot(s)} />
    <cf-input aria-label="Three" value={s.c} oncf-change={fieldChange(s)} />
    <cf-input aria-label="Four" oncf-submit={rowSubmit(s)} />
    <input aria-label="Five" value={s.e} onChange={fieldNative(s)} />
    {s.a.map((l) => <p><a href={l.url}>row message</a> {l.url}</p>)}
    {s.b.map((l) => <p><a href={l.url}>row e.message</a> {l.url}</p>)}
    <p><a href={s.c}>field cf-input</a> {s.c}</p>
    {s.d.map((l) => <p><a href={l.url}>row cf-input submit</a> {l.url}</p>)}
    <p><a href={s.e}>field native</a> {s.e}</p>
  </main>),
}));
