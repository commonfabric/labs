/** @jsxImportSource @commonfabric/pattern-language */
import {
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  greetings: PerSpace<Default<{ text: string }[], []>>;
  mine: PerUser<Default<string, "not greeted">>;
}
/** Sent once, as the creator of the instance. */
const open = handler<{ text: string }, State>(({ text }, s) => {
  s.greetings.push({ text });
});
/** Sent once for each person. */
const greet = handler<{ text: string }, State>(({ text }, s) => {
  s.mine = text;
});

export default pattern((s: PatternState<State>) => {
  const opening = open(s);
  const greeting = greet(s);
  const whole = once(opening, { text: "open" });
  const own = once<PerUser<boolean>>(greeting, { text: "hello" });
  const ownWaits = own.pending;
  return {
    opening,
    greeting,
    ownWaits,
    [UI]: (
      <main>
        <p>greetings {s.greetings.length}, mine {s.mine}</p>
        <p>creator's call waits: {whole.pending ? "yes" : "no"}</p>
        <p>own call waits: {own.pending ? "yes" : "no"}</p>
        <p>own call waits, by a constant: {ownWaits ? "yes" : "no"}</p>
        {own.pending && <p>Shown while it waits.</p>}
      </main>
    ),
  };
});
