/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/** The log says whether `text` carries the authorship of the person who sends the event. */
import { type Default, handler, pattern, type PatternState, principalOf, UI } from "@commonfabric/pattern-language";
interface State { constant: Default<string, "constant of the pattern">; shared: Default<string, "">; log: Default<{ how: string; text: string }[], []> }
const share = handler<{ message: string }, State>((e, s) => { s.shared = e.message; });
const store = handler<{ text: string; how: string }, State>((e, s, { issuer }) => { s.log.push({ how: e.how, text: principalOf(e.text, "authored-by") === issuer ? `authored by the sender: ${e.text}` : `no authorship: ${e.text}` }); });
export default pattern((s: PatternState<State>) => {
  const st = store(s);
  return { shared: s.shared, log: s.log.map((l) => ({ how: l.how, text: l.text })), [UI]: (<main>
    <p id="last">{s.shared}</p>
    <cf-message-input aria-label="Share" buttonText="Share" oncf-send={share(s)} />
    <button type="button" onClick={() => st({ how: "shared", text: s.shared })}>Copy shared</button>
    <button type="button" onClick={() => st({ how: "constant", text: s.constant })}>Copy constant</button>
    <ul>{s.log.map((l) => <li>{`${l.how}: ${l.text}`}</li>)}</ul></main>) };
});
